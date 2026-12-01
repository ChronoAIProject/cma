use super::super::cleanup_scheduling_tests::ScopedDeleteFixture;
use super::paused_stop::{
    park_parent, publish_retirement, ready_agent, release_original_home, seal_retirement,
};
use super::*;
use crate::sandbox::native_retire::RetirementPublication;
use crate::store::MongoSandboxStore;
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

fn router(harness: &Harness<MongoSandboxStore>) -> Router {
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
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn public_owner_controls_and_retirement_preserve_provider_finality() {
    for state in ["absent", "present", "unavailable"] {
        let fixture = ScopedDeleteFixture::new().await;
        let harness = &fixture.harness;
        let ready = ready_agent(&fixture, "public-missing-runtime").await;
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
        park_parent(harness, &ready, true).await;
        let paused = harness.stored(&ready.id).await;
        assert_eq!(
            call(&app, &paused, Method::POST, "/stop").await,
            StatusCode::CONFLICT
        );
        assert_eq!(harness.stored(&ready.id).await, paused);

        if state != "present" {
            harness.adapter.teardown(&harness.runtime).await.unwrap();
        }
        let before = harness.backend.requests().await;
        let seal = seal_retirement(&harness.store, &paused).await;
        let deleted = harness.stored(&ready.id).await;
        assert_eq!(deleted.status, AgentStatus::Deleted);
        assert_eq!(deleted.work.original_open, ready.work.original_open);
        assert_eq!(
            deleted.conversation.conversation_id,
            ready.conversation.conversation_id
        );
        assert_eq!(
            publish_retirement(&harness.store, &seal).await,
            RetirementPublication::Pending
        );

        harness
            .backend
            .set_inventory_unavailable(state == "unavailable");
        let inventory = harness.adapter.runtime_inventory().await;
        match state {
            "present" => assert!(inventory
                .unwrap()
                .iter()
                .any(|runtime| runtime.sandbox_id == ready.sandbox_id.as_str())),
            "unavailable" => assert!(inventory.is_err()),
            "absent" => {
                let inventory = inventory.unwrap();
                assert!(inventory
                    .iter()
                    .all(|runtime| runtime.sandbox_id != ready.sandbox_id.as_str()));
                release_original_home(harness, &seal).await;
            }
            _ => unreachable!(),
        }
        let publication = publish_retirement(&harness.store, &seal).await;
        if state == "absent" {
            assert!(matches!(publication, RetirementPublication::Retired { .. }));
        } else {
            assert_eq!(publication, RetirementPublication::Pending);
        }

        for _ in 0..2 {
            assert_eq!(
                call(&app, &deleted, Method::DELETE, "").await,
                StatusCode::ACCEPTED
            );
        }
        assert_eq!(harness.stored(&ready.id).await, deleted);
        assert_eq!(harness.backend.requests().await, before);
        harness.backend.set_inventory_unavailable(false);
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
        fixture.database.drop().await.unwrap();
    }
}
