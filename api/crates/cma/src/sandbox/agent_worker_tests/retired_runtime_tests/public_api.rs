use super::paused_stop::{retire_paused_parent_with_pending_stop, stop_lease};
use super::*;
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
    Router,
};
use layer2_core::{
    Authorization, Capability, OperationClaim, OperationReservation, OperationStore, StoreError,
};
use layer3_adapter::wire::v4::{
    BootstrapRuntimePayload, BootstrapRuntimeRequest, CommandPlan, CredentialPlan,
    MutationProvenance, RuntimeIdentity, WorkspacePlan,
};
use tower::ServiceExt;

struct Operations;
#[async_trait::async_trait]
impl OperationStore for Operations {
    async fn reserve(&self, _: &OperationClaim) -> Result<OperationReservation, StoreError> {
        Ok(OperationReservation::Acquired)
    }
    async fn complete(&self, _: &OperationClaim, _: Vec<u8>) -> Result<(), StoreError> {
        Ok(())
    }
}

fn router(harness: &Harness) -> Router {
    crate::projections::AgentProjectionServices::new(
        layer1_public::agent_page::AgentPageOrigin::new("https://cma.example").unwrap(),
        harness.store.clone(),
        Arc::new(layer2_core::profiles::store::InMemoryProfileStore::default()),
        harness.registry.clone(),
        Arc::new(crate::projections::UnavailableSandboxResources),
        RuntimeCapabilities::new([RuntimeCapability::Conversation]),
    )
    .router(Arc::new(Operations))
}

async fn call(app: &Router, agent: &Agent, method: Method, suffix: &str) -> StatusCode {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("/api/v1/agents/{}{suffix}", agent.id))
        .header("content-type", "application/json")
        .header("Idempotency-Key", uuid::Uuid::new_v4().to_string())
        .body(Body::from("{}"))
        .unwrap();
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(agent.owner.clone()));
    request
        .extensions_mut()
        .insert(Authorization::new([Capability::UseOwnSandboxes]));
    app.clone().oneshot(request).await.unwrap().status()
}

#[tokio::test]
async fn public_owner_stop_and_delete_settle_only_after_provider_absence() {
    for state in ["absent", "present", "unavailable"] {
        let harness = Harness::with_generation(Arc::new(EmptyAgentSkillResolver), 4).await;
        let admitted = harness.admit("public-missing-runtime", Vec::new()).await;
        let ready = harness.drive_ready(&admitted.id).await;
        let unrelated_id = SandboxId::generate();
        let mut unrelated = sandbox(&unrelated_id, ready.owner.clone(), &rfc3339_at(harness.now));
        let unrelated_adapter = super::super::skill_home::attach(
            CodexAdapter::with_backend(harness.backend.clone(), CodexSandboxSpec::default()),
            &mut unrelated,
        );
        let unrelated_runtime = unrelated_adapter
            .provision_runtime(&layer3_adapter::RuntimeProvisionRequest::new(
                1,
                sandbox_spec(&unrelated),
            ))
            .await
            .unwrap();
        let status = unrelated_adapter
            .runtime_status(&unrelated_runtime)
            .await
            .unwrap();
        let rt_op_id =
            layer2_core::DeterministicKeyTree::new(unrelated_id.as_str(), "fixture-bootstrap", 1)
                .supervisor_operation_key("bootstrap_runtime");
        unrelated_adapter
            .bootstrap_runtime(
                &unrelated_runtime,
                &BootstrapRuntimeRequest::new_v4(
                    1,
                    BootstrapRuntimePayload {
                        rt_op_id: rt_op_id.to_string(),
                        credential: CredentialPlan {
                            value: layer3_adapter::RuntimeCredential::new(
                                "unrelated-fixture-authority",
                            ),
                            custody_generation: Some(1),
                            github_route: None,
                        },
                        install: CommandPlan {
                            commands: Vec::new(),
                            timeout_seconds: 10,
                            total_timeout_seconds: 10,
                            output_limit_bytes: 1024,
                        },
                        default_workspace: WorkspacePlan {
                            workspace_id: WorkspaceId::generate().to_string(),
                            name: "unrelated".into(),
                            source: AdapterWorkspaceSource::Init,
                            clone_depth: 1,
                            repository_connection_id: None,
                        },
                    },
                    MutationProvenance {
                        originating_fence: 1,
                        runtime: RuntimeIdentity {
                            sandbox_id: status.sandbox_id,
                            generation: status.generation,
                            home_identity: status.home_identity,
                            boot_id: status.boot_id,
                        },
                        workspace_id: None,
                    },
                ),
            )
            .await
            .unwrap();
        let bootstrapped = unrelated_adapter
            .runtime_status(&unrelated_runtime)
            .await
            .unwrap();
        assert!(bootstrapped.installation_ready);
        let unrelated_before = harness
            .adapter
            .runtime_inventory()
            .await
            .unwrap()
            .into_iter()
            .find(|value| value.sandbox_id == unrelated_id.as_str())
            .unwrap();
        let app = router(&harness);
        assert_eq!(
            call(&app, &ready, Method::DELETE, "").await,
            StatusCode::CONFLICT
        );
        retire_paused_parent_with_pending_stop(&harness, &ready, state != "present", None).await;
        assert_eq!(
            call(&app, &ready, Method::POST, "/stop").await,
            StatusCode::ACCEPTED
        );
        let admitted = harness.stored(&ready.id).await;
        let original_stop = stop_lease(&admitted).clone();
        harness
            .backend
            .set_inventory_unavailable(state == "unavailable");
        harness
            .worker
            .run_one(&ready.id, SystemTime::now())
            .await
            .unwrap();
        let stopped = harness.stored(&ready.id).await;
        // Even the unavailable-inventory case must leave the unrelated runtime
        // intact; restore only the fixture probe to inspect the same identity.
        harness.backend.set_inventory_unavailable(false);
        assert_eq!(
            harness
                .adapter
                .runtime_inventory()
                .await
                .unwrap()
                .into_iter()
                .find(|value| value.sandbox_id == unrelated_id.as_str()),
            Some(unrelated_before.clone())
        );
        if state != "absent" {
            let retry = stop_lease(&stopped);
            assert_eq!(retry.op_id, original_stop.op_id);
            assert_eq!(retry.originating_fence(), original_stop.originating_fence());
            assert!(stopped.stopped_at.is_none());
            assert!(
                stopped.work.attempts > 0,
                "{state} must record the refused cleanup attempt"
            );
            assert_eq!(
                call(&app, &ready, Method::DELETE, "").await,
                StatusCode::CONFLICT
            );
            continue;
        }
        assert_eq!(stopped.status, AgentStatus::Stopped);
        assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
        assert_eq!(
            stopped.conversation.conversation_id,
            ready.conversation.conversation_id
        );
        assert!(stopped.operation_lease().is_none());
        assert!(stopped.operation_fence() >= original_stop.op_fence);
        assert_eq!(stopped.work.original_open, ready.work.original_open);
        // The provider is independently absent; finish the parent fixture's
        // remaining finality steps before exercising record-only deletion.
        let mut parent = harness
            .store
            .get_sandbox(&ready.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let revision = parent.revision;
        parent.credential.current = None;
        parent.credential.delivered = false;
        let at = rfc3339_at(SystemTime::now());
        parent
            .transition(SandboxStatus::Retired, at.clone(), None)
            .unwrap();
        parent.purge_after = Some(at.clone());
        parent.work = SandboxWorkState::settled(at);
        harness.store.save_sandbox(revision, parent).await.unwrap();
        for _ in 0..2 {
            assert_eq!(
                call(&app, &ready, Method::DELETE, "").await,
                StatusCode::ACCEPTED
            );
        }
        let effects = harness.backend.requests().await;
        harness
            .worker
            .run_one(&ready.id, SystemTime::now())
            .await
            .unwrap();
        let deleted = harness.stored(&ready.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert!(deleted.operation_lease().is_none());
        assert_eq!(deleted.work.original_open, ready.work.original_open);
        assert_eq!(
            harness.backend.requests().await,
            effects,
            "cleanup cannot restart work or invent runtime receipts"
        );
        assert_eq!(
            harness
                .adapter
                .runtime_inventory()
                .await
                .unwrap()
                .into_iter()
                .find(|value| value.sandbox_id == unrelated_id.as_str()),
            Some(unrelated_before)
        );
    }
}
