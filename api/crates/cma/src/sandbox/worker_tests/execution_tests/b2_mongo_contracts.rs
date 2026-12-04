use super::*;
#[path = "b2_mongo_contracts/bootstrap.rs"]
mod bootstrap;
pub(super) use bootstrap::{exercise_bootstrap_policy_replay, Source};
#[path = "b2_mongo_contracts/cold_faults.rs"]
mod cold_faults;
#[path = "b2_mongo_contracts/phase_c_identity.rs"]
mod phase_c_identity;
#[path = "b2_mongo_contracts/prepared_publication_tests.rs"]
mod prepared_publication_tests;
#[path = "b2_mongo_contracts/rollback.rs"]
mod rollback;
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, PhaseBError, QuiescenceAuthority, QuiescenceEvidence,
    QuiescenceProof,
};
use crate::store::{MongoProfileStore, MongoSandboxStore};
pub(super) use cold_faults::InstallationHome;
use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use mongodb::bson::{doc, Document};
use rollback::{fixture_home, verify_create_rollback, HomeInterruption};

pub(super) fn allocation_proof(ctx: &OperationContext, pods: usize) -> Option<QuiescenceProof> {
    QuiescenceProof::confirm(
        ctx,
        QuiescenceEvidence::Allocation {
            authority: QuiescenceAuthority {
                action_key: ctx.quiescence_key().to_string(),
                runtime_generation: ctx.runtime_generation,
                owner_member: ctx.lease.owner_member.clone(),
                owner_epoch: ctx.owner_epoch,
            },
            target: ctx.quiescence_target.clone(),
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods: pods,
        },
    )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn b2_failed_create_releases_slot_and_activates_debts_in_one_commit() {
    verify_create_rollback(HomeInterruption::AfterDispatch, bootstrap::Source::Managed).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_home_reply_loss_recovers_the_original_scoped_allocation() {
    cold_faults::cold_home_reply_loss_recovers_the_original_scoped_allocation().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn third_crash_releases_owner_slot_with_both_debts() {
    cold_faults::third_crash_releases_owner_slot_with_both_debts().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn undispatched_home_reservation_releases_without_creating_storage() {
    verify_create_rollback(HomeInterruption::BeforeDispatch, bootstrap::Source::Managed).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn supplied_key_rollback_has_only_the_original_home_debt() {
    verify_create_rollback(HomeInterruption::AfterDispatch, bootstrap::Source::Provided).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ten_failed_creates_release_owner_slot_for_the_eleventh() {
    rollback::ten_failed_creates_release_owner_slot_for_the_eleventh().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_prepared_claim_guard_retains_exact_authority_and_workspace_proof() {
    Box::pin(native_prepared_claim_guard_retains_exact_authority_and_workspace_proof_scenario()).await;
}

async fn native_prepared_claim_guard_retains_exact_authority_and_workspace_proof_scenario() {
    use crate::sandbox::credential::tests::RoutedCredentialProvider;

    let (store, database) = create_store().await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let provider = RoutedCredentialProvider::new(custody.clone()).await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let parent = store
        .claimed_prepared_create_fixture(harness.create().await)
        .await;
    let receipt = store
        .read_owned_prepared_create(&parent)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(receipt.reserved.home, parent.lifecycle.home);
    assert!(receipt.reserved.workspaces[0].is_ready());
    let mut wrong_owner = parent.clone();
    wrong_owner.owner = SubjectId::new("different-owner");
    let mut wrong_origin = parent.clone();
    wrong_origin.origin = SandboxOrigin::Lifecycle {
        operation_id: "different-create".into(),
    };
    let mut wrong_profile = parent.clone();
    wrong_profile.profile.id = SandboxProfileId::generate();
    let ctx = store
        .stage_prepared_create_fixture(&parent, &layer2_core::now_rfc3339(), true)
        .await;
    let sandboxes = database.collection::<Document>("sandboxes");
    for mismatch in [wrong_owner, wrong_origin, wrong_profile] {
        assert!(store
            .read_owned_prepared_create(&mismatch)
            .await
            .unwrap()
            .is_none());
        let SandboxOrigin::Lifecycle { operation_id } = &mismatch.origin else {
            panic!("expected a Lifecycle origin in the mismatch fixture");
        };
        let admission = SandboxAdmission::new(
            mismatch.clone(),
            SandboxAdmissionName::Allocate(mismatch.name.clone()),
            1,
            mismatch.created_at.clone(),
        )
        .unwrap();
        assert_eq!(
            sandboxes
                .update_one(
                    doc! {"_id": parent.id.as_str()},
                    doc! {"$set": {
                        "owner": mismatch.owner.as_str(),
                        "origin_operation_id": operation_id,
                        "admission_fingerprint": admission.admission_fingerprint,
                        "record": mongodb::bson::serialize_to_document(&mismatch).unwrap(),
                    }},
                )
                .await
                .unwrap()
                .matched_count,
            1,
        );
        assert!(store.read_executing_create(&ctx).await.unwrap().is_some());
        assert!(matches!(
            harness
                .worker
                .execute_prepared_create_in_fixture_scope(
                    &store,
                    &provider.controller,
                    &custody,
                    &ctx
                )
                .await,
            Err(PhaseBError::Fatal)
        ));
    }
    assert!(provider.mint_requests().is_empty());
    assert!(harness.actions.snapshot().is_empty());
    assert!(harness.backend.requests().await.is_empty());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn prepared_hit_transfers_all_or_none_and_fires_first_command_once() {
    use crate::sandbox::credential::tests::{sandbox, RoutedCredentialProvider};
    use crate::sandbox::worker::native_create::PreparedCreateReceipt;
    use layer2_core::sandbox::store::{AgentStore as _, WorkspaceStore as _, WorktreeStore as _};
    use layer2_core::sandbox::{AgentStatus, WorkspaceStatus, WorktreeStatus};
    use layer3_adapter::wire::v4::{
        PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse, PreparedAgentResources,
    };

    let (store, database) = create_store().await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let provider = RoutedCredentialProvider::new(custody.clone()).await;
    let parent = store.claimed_prepared_create_fixture(sandbox()).await;
    let lineage = store
        .read_owned_prepared_create(&parent)
        .await
        .unwrap()
        .unwrap();
    let workspace = &lineage.reserved.workspaces[0];
    let member = &workspace.agents[0];
    let hierarchy = [
        ("sandboxes", parent.id.as_str(), "provisioning", "active"),
        ("workspaces", workspace.id.as_str(), "preparing", "ready"),
        (
            "worktrees",
            member.worktree_id.as_str(),
            "creating",
            "ready",
        ),
        ("agents", member.id.as_str(), "starting", "ready"),
    ];
    let at = layer2_core::now_rfc3339();
    let commands = database.collection::<Document>("agent_commands");
    let command_filter = doc! {"agent_id": member.id.as_str()};
    store
        .stage_prepared_create_fixture(&parent, &at, false)
        .await;
    for (collection, id, _, _) in hierarchy {
        assert_eq!(
            database
                .collection::<Document>(collection)
                .count_documents(doc! {"_id": id})
                .await
                .unwrap(),
            0
        );
    }
    assert_eq!(
        commands
            .count_documents(command_filter.clone())
            .await
            .unwrap(),
        0
    );
    let ctx = store
        .stage_prepared_create_fixture(&parent, &at, true)
        .await;
    let mut leases = std::collections::BTreeMap::new();
    for (collection, id, admitted, _) in hierarchy {
        let document = database
            .collection::<Document>(collection)
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(document.get_str("status").unwrap(), admitted);
        leases.insert(
            collection,
            document.get_document("op_lease").unwrap().clone(),
        );
    }
    let waiting = store.get_agent(&member.id).await.unwrap().unwrap();
    assert_eq!(waiting.work.resolved_skills, member.skills);
    assert_eq!(waiting.work.warm_conversation_id, member.conversation_id);
    let admitted_command = commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        admitted_command.get_str("status").unwrap(),
        "pending_startup"
    );
    let parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let retained = store
        .read_owned_prepared_create(&parent)
        .await
        .unwrap()
        .unwrap();
    let material = provider
        .controller
        .issue_for_create(&custody, &parent, &ctx, SystemTime::now())
        .await
        .unwrap();
    let result = || PreparedCreateReceipt {
        parent: parent.clone(),
        lineage: retained.clone(),
        credential: material.authority.clone(),
        resources: PrepareAgentResourcesResponse::new(
            ctx.lease.op_fence,
            PrepareAgentResourcesReceipt {
                rt_op_id: ctx
                    .keys()
                    .supervisor_operation_key("prepare_agent_resources")
                    .to_string(),
                resources: PreparedAgentResources {
                    agent_id: layer3_adapter::AgentSlot::new(member.id.as_str()),
                    worktree_path: "/home/cma/workspace/.worktrees/wt-1".into(),
                    branch: crate::sandbox::native_prepared::prepared_worktree_branch(
                        parent.id.as_str(),
                    ),
                    base_commit: workspace.resolved_commit.clone().unwrap(),
                    home: format!("/home/cma/.cma/agents/{}/home", member.id),
                },
                conversation_id: layer3_adapter::ConversationId::new(
                    member.conversation_id.as_deref().unwrap(),
                ),
                output_stream_id: uuid::Uuid::from_u128(1),
            },
        ),
    };
    let mut mismatched = result();
    mismatched
        .resources
        .receipt
        .resources
        .branch
        .push_str("-different");
    assert_eq!(
        store
            .commit_prepared_create(&ctx, &custody, mismatched, &at)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        commands
            .find_one(command_filter.clone())
            .await
            .unwrap()
            .unwrap()
            .get_str("status")
            .unwrap(),
        "pending_startup"
    );
    assert_eq!(
        store
            .commit_prepared_create(&ctx, &custody, result(), &at)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    let later = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(2));
    let reopened = MongoSandboxStore::open(database.client(), database.name())
        .await
        .unwrap();
    let events = reopened.sandbox_events(&parent.id, 0, 20).await.unwrap();
    let mut published = Vec::new();
    let agent_fence = leases["agents"].get_i64("op_fence").unwrap();
    for (collection, id, _, ready) in hierarchy {
        let document = database
            .collection::<Document>(collection)
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(document.get_str("status").unwrap(), ready);
        match collection {
            "agents" => {
                rollback::assert_prepared_attachment(&document, &parent, &result().resources);
                assert_eq!(
                    document.get_document("op_lease").unwrap(),
                    &doc! {"op_fence": agent_fence}
                );
                assert_eq!(
                    document.get_document("agent_settled_operation").unwrap(),
                    &doc! {
                        "operation_id": leases["agents"].get_str("op_id").unwrap(),
                        "op_fence": agent_fence,
                        "observation_generation": document.get_i64("revision").unwrap(),
                    }
                );
            }
            "workspaces" | "worktrees" => {
                assert_eq!(
                    document.get_document("op_lease").unwrap(),
                    &leases[collection]
                );
            }
            _ => {}
        }
        published.push((collection, id, document));
    }
    let ready_workspace = reopened
        .get_workspace(&workspace.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ready_workspace.status, WorkspaceStatus::Ready);
    assert!(!ready_workspace.has_pending_operation());
    assert!(ready_workspace.work.lease.is_none());
    let tree = reopened
        .get_worktree(&member.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(tree.status, WorktreeStatus::Ready);
    assert_eq!(tree.agent_id.as_ref(), Some(&member.id));
    let agent = reopened.get_agent(&member.id).await.unwrap().unwrap();
    assert_eq!(agent.status, AgentStatus::Ready);
    assert!(agent.operation_lease().is_none());
    assert_eq!(agent.operation_fence(), u64::try_from(agent_fence).unwrap());
    let command = commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.get_str("status").unwrap(), "queued");
    assert_eq!(
        command.get_i64("startup_release_fence").unwrap(),
        agent_fence
    );
    assert_eq!(command.get("_id"), admitted_command.get("_id"));
    assert_eq!(
        command
            .get_document("record")
            .unwrap()
            .get_document("receipt")
            .unwrap(),
        admitted_command
            .get_document("record")
            .unwrap()
            .get_document("receipt")
            .unwrap()
    );
    assert_eq!(
        reopened
            .commit_prepared_create(&ctx, &custody, result(), &later)
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    assert_eq!(
        reopened.sandbox_events(&parent.id, 0, 20).await.unwrap(),
        events
    );
    for (collection, id, document) in published {
        assert_eq!(
            database
                .collection::<Document>(collection)
                .find_one(doc! {"_id": id})
                .await
                .unwrap()
                .unwrap(),
            document,
        );
    }
    assert_eq!(
        commands.find_one(command_filter.clone()).await.unwrap(),
        Some(command)
    );
    assert_eq!(commands.count_documents(command_filter).await.unwrap(), 1);
    assert_eq!(provider.mint_requests().len(), 1);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lost_mint_reply_then_retire_closes_late_issuance() {
    rollback::lost_mint_reply_then_retire_closes_late_issuance().await;
}

#[path = "b2_mongo_contracts/k1_workspace.rs"]
mod k1_workspace;
pub(in crate::sandbox::worker_tests) use k1_workspace::active_workspace_policy_fixture;
async fn create_store() -> (MongoSandboxStore, mongodb::Database) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_b2_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let profiles = MongoProfileStore::open(&client, &name).await.unwrap();
    profiles
        .seed_default_profiles(
            &crate::store::DefaultProfileSpec {
                cpu_millis: 1_000,
                memory_mib: 1_024,
                agent_model: "fixture-model".into(),
                agent_effort: ThinkingEffort::High,
            },
            ProfileCapacityBounds {
                min_cpu_millis: 100,
                max_cpu_millis: 8_000,
                min_memory_mib: 128,
                max_memory_mib: 16_384,
            },
            &[],
        )
        .await
        .unwrap();
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.install_sandbox_admission_routing_fixture().unwrap();
    (store, database)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn initial_runtime_release_preserves_admitted_agent_digest_after_release_advances() {
    rollback::initial_runtime_release_preserves_admitted_agent_digest_after_release_advances()
        .await;
}

async fn admit(store: &MongoSandboxStore, mut admitted: Sandbox, at: &str) -> OperationContext {
    let id = admitted.id.clone();
    admitted.name = "create-fixture".into();
    store
        .admit_sandbox(
            SandboxAdmission::new(
                admitted,
                SandboxAdmissionName::Allocate("create-fixture".into()),
                1,
                at.to_owned(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    store
        .read_admitted_sandbox_operation(&id, layer2_core::sandbox_shard_id(id.as_str()))
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn supplied_key_bootstrap_replays_without_issuer_or_mint_guard() {
    bootstrap::exercise_bootstrap_replay(bootstrap::Source::Provided).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_bootstrap_replays_one_claim_one_mint_one_install() {
    bootstrap::exercise_bootstrap_replay(bootstrap::Source::Managed).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn binding_key_create_uses_original_workspace_and_never_mints() {
    bootstrap::exercise_bootstrap_replay(bootstrap::Source::Binding).await;
    verify_create_rollback(HomeInterruption::AfterDispatch, bootstrap::Source::Binding).await;
}
