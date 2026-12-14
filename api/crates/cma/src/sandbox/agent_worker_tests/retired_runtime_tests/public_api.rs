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
                            github_public_only: false,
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
        let app = router(harness);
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

pub(super) async fn pin_bootstrap_open(
    fixture: &ScopedDeleteFixture,
    claim: &layer2_core::sandbox::store::AgentStartupClaim,
) {
    use layer3_adapter::wire::v4::{
        AgentProcessPlan, AgentResourcePlan, OpenAgentCompletePayload, WorktreeTarget,
    };
    let payload = OpenAgentCompletePayload {
        rt_op_id: claim
            .lease
            .effect_keys(claim.agent.id.as_str())
            .supervisor_operation_key("open_agent_complete")
            .to_string(),
        resources: AgentResourcePlan {
            agent_id: AgentSlot::new(claim.agent.id.as_str()),
            worktree: WorktreeTarget {
                workspace: claim.workspace.name.clone(),
                name: claim.worktree.name.clone(),
            },
            base: claim.workspace.resolved_commit.clone().unwrap(),
            files: vec![],
            symlinks: vec![],
            skills: vec![],
        },
        launch: AgentProcessPlan {
            program: "fixture-agent".into(),
            args: vec![],
            env: Default::default(),
        },
    };
    fixture
        .harness
        .store
        .scoped_agent_startup_writes()
        .unwrap()
        .pin_fixture_startup_open(claim, &payload)
        .await
        .unwrap();
}

pub(super) async fn finish_pinned_bootstrap_controls(
    fixture: &ScopedDeleteFixture,
    source: &Harness,
    scope: &layer2_core::agent_ownership::WorkScope<'_>,
    candidate: &layer2_core::agent_ownership::ScopedCandidate<AgentId>,
) {
    use cma_am_mongo_primitives::guarded::TransitionOutcome;
    use layer2_core::sandbox::lifecycle::ActiveOpLease;
    use layer2_core::sandbox::store::{AgentWorkPublicationLineage, AgentWorkPublicationParents};
    use layer3_adapter::wire::{
        v4::{MutationProvenance, PurgeAgentSlotPayload, WorktreeTarget},
        FencedRequest,
    };
    use mongodb::bson::doc;

    let store = &fixture.harness.store;
    let id = &candidate.id;
    let stopping = fixture.harness.stored(id).await;
    let history = store.agent_log(id, 0, 32).await.unwrap();
    let pinned = fixture.row(id).await;
    let (_, parent, workspace, worktree, stop, status, _) = store
        .claim_scoped_agent_control(scope, candidate, SystemTime::now())
        .await
        .unwrap()
        .expect("durably pinned Open requires physical Stop");
    let claimed = fixture.harness.stored(id).await;
    assert_eq!(status, AgentStatus::Stopping);
    assert_eq!(claimed.revision, stopping.revision);
    assert_eq!(claimed.operation_lease(), Some(&stop));
    assert_eq!(store.agent_log(id, 0, 32).await.unwrap(), history);
    let row = fixture.row(id).await;
    assert!(!row.contains_key("agent_stop_finality"));
    for field in ["startup_open_payload", "startup_open_provenance"] {
        assert_eq!(
            row.get_document(field).unwrap(),
            pinned.get_document(field).unwrap()
        );
    }
    let (runtime, ack) = bootstrap_stop_ack(source, id, &workspace.id, &stop).await;
    let provenance = |lease: &ActiveOpLease| MutationProvenance {
        originating_fence: lease.originating_fence(),
        runtime: runtime.clone(),
        workspace_id: Some(workspace.id.to_string()),
    };
    assert_eq!(
        store
            .settle_scoped_owner_stop(
                &claimed,
                &stop,
                &ack,
                &AgentWorkPublicationParents {
                    sandbox_revision: parent.revision,
                    workspace_revision: workspace.revision,
                    worktree_revision: worktree.revision,
                    lineage: AgentWorkPublicationLineage::Authorized,
                },
                layer2_core::now_rfc3339()
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    let stopped = fixture.harness.stored(id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    assert_eq!(
        stopped.conversation.last_seq,
        stopping.conversation.last_seq + 1
    );
    assert!(matches!(
        store
            .agent_log_entry(id, stopped.conversation.last_seq)
            .await
            .unwrap()
            .unwrap()
            .kind,
        AgentLogKind::Stopped { .. }
    ));
    assert_ne!(
        fixture
            .row(id)
            .await
            .get_document("agent_stop_finality")
            .unwrap(),
        &doc! {"kind": "undispatched"}
    );

    let request = AgentDeleteRequest {
        target: AgentControlTarget::from(&stopped),
        requested_at: layer2_core::now_rfc3339(),
    };
    store.schedule_agent_delete(request.clone()).await.unwrap();
    let deleting = fixture.harness.stored(id).await;
    let (_, _, _, tree, delete, status, _) = store
        .claim_scoped_agent_control(scope, candidate, SystemTime::now())
        .await
        .unwrap()
        .expect("durably pinned Open requires physical Delete");
    assert_eq!(status, AgentStatus::Deleting);
    let claimed = fixture.harness.stored(id).await;
    assert_eq!(claimed.operation_lease(), Some(&delete));
    assert_eq!(claimed.revision, deleting.revision);
    assert_eq!(
        claimed.conversation.last_seq,
        deleting.conversation.last_seq
    );
    assert!(!fixture.row(id).await.contains_key("agent_delete_finality"));
    let purge = FencedRequest::new_v4(
        delete.op_fence,
        PurgeAgentSlotPayload {
            rt_op_id: delete
                .effect_keys(id.as_str())
                .supervisor_operation_key("purge_agent_slot")
                .to_string(),
            slot: AgentSlot::new(id.as_str()),
            worktree: Some(WorktreeTarget {
                workspace: workspace.name.clone(),
                name: tree.name,
            }),
        },
        provenance(&delete),
    );
    let reply = source
        .adapter
        .purge_agent_slot(&source.runtime, &purge)
        .await
        .unwrap();
    assert_eq!(
        store
            .finish_active_agent_delete(
                &claimed,
                &delete,
                &purge,
                &reply,
                &layer2_core::now_rfc3339()
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    let deleted = fixture.harness.stored(id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert_eq!(
        store
            .get_worktree(&deleted.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    fixture
        .assert_deleted_replay_and_history(request, &stopped, &deleted)
        .await;
}

pub(super) async fn bootstrap_stop_ack(
    source: &Harness,
    id: &AgentId,
    workspace: &layer2_core::WorkspaceId,
    stop: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> (
    RuntimeIdentity,
    crate::sandbox::agent_process_proof::DurableAgentControlReceipt,
) {
    use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
    use layer3_adapter::wire::{v4::StopAgentPayload, FencedRequest};
    let state = source
        .adapter
        .runtime_status(&source.runtime)
        .await
        .unwrap();
    let runtime = RuntimeIdentity {
        sandbox_id: state.sandbox_id,
        generation: state.generation,
        home_identity: state.home_identity,
        boot_id: state.boot_id,
    };
    let provenance = MutationProvenance {
        originating_fence: stop.originating_fence(),
        runtime: runtime.clone(),
        workspace_id: Some(workspace.to_string()),
    };
    let request = FencedRequest::new_v4(
        stop.op_fence,
        StopAgentPayload {
            rt_op_id: stop
                .effect_keys(id.as_str())
                .supervisor_operation_key("stop_agent")
                .to_string(),
            slot: AgentSlot::new(id.as_str()),
        },
        provenance,
    );
    let reply = source
        .adapter
        .stop_agent(&source.runtime, &request)
        .await
        .unwrap();
    let ack = DurableAgentControlReceipt::stop(&request, reply).unwrap();
    (runtime, ack)
}

pub(super) async fn publish_bootstrap_workspace_profile(
    fixture: &ScopedDeleteFixture,
    workspace: &Workspace,
) -> layer2_core::profiles::WorkspaceProfileSnapshot {
    use layer2_core::profiles::{ProfileVisibility, WorkspaceProfile, WorkspaceProfileStore};
    let profiles =
        crate::store::MongoProfileStore::open(fixture.database.client(), fixture.database.name())
            .await
            .unwrap();
    let at = layer2_core::now_rfc3339();
    profiles
        .create_workspace_profile(WorkspaceProfile {
            internal: false,
            id: workspace.profile.id.clone(),
            owner: workspace.owner.clone(),
            name: "Bootstrap Workspace".into(),
            description: String::new(),
            visibility: ProfileVisibility::Private,
            forked_from: None,
            uses_count: 0,
            draft: workspace.profile.content.clone(),
            draft_version: 1,
            created_at: at.clone(),
            updated_at: at.clone(),
            retired_at: None,
        })
        .await
        .unwrap();
    let published = profiles
        .publish_workspace_profile(&workspace.profile.id, 1, at)
        .await
        .unwrap();
    layer2_core::profiles::WorkspaceProfileSnapshot::from(&published)
}
