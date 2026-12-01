use super::*;

#[path = "b2_mongo_contracts/rollback.rs"]
mod rollback;
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::sandbox::worker::fenced_timeout::{Confirmed, OperationContext, PhaseBError};
use crate::store::{MongoProfileStore, MongoSandboxStore};
use layer2_core::profiles::{ProfileCapacityBounds, ThinkingEffort};
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};
use mongodb::bson::{doc, Document};
use rollback::{fixture_home, verify_create_rollback, HomeInterruption, InstallationHome};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn b2_failed_create_releases_slot_and_activates_debts_in_one_commit() {
    verify_create_rollback(HomeInterruption::AfterDispatch, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn third_crash_releases_owner_slot_with_both_debts() {
    verify_create_rollback(HomeInterruption::AfterBoot, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn undispatched_home_reservation_releases_without_creating_storage() {
    verify_create_rollback(HomeInterruption::BeforeDispatch, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn supplied_key_rollback_has_only_the_original_home_debt() {
    verify_create_rollback(HomeInterruption::AfterDispatch, true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn ten_failed_creates_release_owner_slot_for_the_eleventh() {
    rollback::ten_failed_creates_release_owner_slot_for_the_eleventh().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn native_prepared_claim_guard_retains_exact_authority_and_workspace_proof() {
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
        assert_eq!(
            sandboxes
                .update_one(
                    doc! {"_id": parent.id.as_str()},
                    doc! {"$set": {
                        "owner": mismatch.owner.as_str(),
                        "record": mongodb::bson::serialize_to_document(&mismatch).unwrap(),
                    }},
                )
                .await
                .unwrap()
                .matched_count,
            1,
        );
        assert!(matches!(
            harness
                .worker
                .execute_prepared_create(&store, &provider.controller, &custody, &ctx)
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
    use crate::sandbox::credential::tests::RoutedCredentialProvider;
    use crate::sandbox::worker::native_create::PreparedCreateReceipt;
    use layer3_adapter::wire::v4::{
        PrepareAgentResourcesReceipt, PrepareAgentResourcesResponse, PreparedAgentResources,
    };

    let (store, database) = create_store().await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let provider = RoutedCredentialProvider::new(custody.clone()).await;
    let harness = Harness::new(Vec::new(), 0, Duration::ZERO).await;
    let parent = store
        .claimed_prepared_create_fixture(harness.create().await)
        .await;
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
    let ctx = store
        .stage_prepared_create_fixture(&parent, &at, true)
        .await;
    for (collection, id, admitted, _) in hierarchy {
        let document = database
            .collection::<Document>(collection)
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(document.get_str("status").unwrap(), admitted);
    }
    let commands = database.collection::<Document>("agent_commands");
    let command_filter = doc! {"agent_id": member.id.as_str()};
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
    assert_eq!(
        store
            .commit_prepared_create(&ctx, &custody, result(), &at)
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );
    for (collection, id, _, ready) in hierarchy {
        let document = database
            .collection::<Document>(collection)
            .find_one(doc! {"_id": id})
            .await
            .unwrap()
            .unwrap();
        assert_eq!(document.get_str("status").unwrap(), ready);
        if collection == "agents" {
            rollback::assert_prepared_attachment(&document, &parent, &result().resources);
        }
    }
    let command = commands
        .find_one(command_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(command.get_i64("startup_release_fence").unwrap(), 1);
    assert_eq!(commands.count_documents(command_filter).await.unwrap(), 1);
    assert_eq!(provider.mint_requests().len(), 1);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn lost_mint_reply_then_retire_closes_late_issuance() {
    rollback::lost_mint_reply_then_retire_closes_late_issuance().await;
}

async fn create_store() -> (MongoSandboxStore, mongodb::Database) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let name = format!("cma_b2_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let mut profiles = MongoProfileStore::open(&client, &name).await.unwrap();
    profiles
        .seed_default_profiles(
            &crate::store::default_profiles::DefaultProfileSpec {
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
    exercise_bootstrap_replay(true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn cold_bootstrap_replays_one_claim_one_mint_one_install() {
    exercise_bootstrap_replay(false).await;
}

async fn exercise_bootstrap_replay(provided: bool) {
    use crate::sandbox::credential::tests::RoutedCredentialProvider;
    use layer2_core::sandbox::{binding::ProvidedCredential, SandboxCredentialSource};

    let (store, database) = create_store().await;
    let custody = Arc::new(store.create_credential_custody_fixture().await);
    let harness = Harness::new(vec!["true".into()], 0, Duration::ZERO).await;
    let mut sandbox = harness.create().await;
    let key = ProvidedCredential::new("nyx_fixture_supplied_0000000000000001".into()).unwrap();
    let provider = if provided {
        sandbox.credential.source = SandboxCredentialSource::Provided {
            key_sha256: key.sha256(),
        };
        let material =
            ManagedSandboxCredentials::provided_material(&sandbox.id, &sandbox.owner, &[], &key)
                .unwrap();
        custody.insert(material).await.unwrap();
        None
    } else {
        Some(RoutedCredentialProvider::new(custody.clone()).await)
    };
    let credentials = provider
        .as_ref()
        .map(|provider| provider.controller.as_ref());
    sandbox.work.execution = Some(custom_execution());
    let at = layer2_core::now_rfc3339();
    let ctx = admit(&store, sandbox, &at).await;
    store.begin_cold_create_allocation(&ctx).await.unwrap();
    let mut parent = store.read_executing_create(&ctx).await.unwrap().unwrap();
    let home = fixture_home(&ctx.sandbox_id);
    let attachment = home.attachment().unwrap();
    parent.lifecycle.home = Some(Box::new(home));
    let make_adapter = || {
        Arc::new(
            CodexAdapter::with_backend(harness.backend.clone(), CodexSandboxSpec::default())
                .with_home_volumes(Arc::new(InstallationHome(attachment.clone()))),
        ) as Arc<dyn SandboxAdapter>
    };
    let adapter = make_adapter();
    let original = harness.worker_with_adapter("original", adapter.clone());
    // This fixture's fresh backend assigns runtime-1 to its first allocation.
    let runtime = RuntimeHandle::new("runtime-1");
    let before = parent.revision;
    parent.revision += 1;
    store
        .save_cold_create_progress(&ctx, before, &parent)
        .await
        .unwrap();
    let bootstrap_key = ctx.keys().supervisor_operation_key("bootstrap");
    harness.backend.record_credential_requests();
    harness
        .backend
        .lose_next_lifecycle_response(&runtime, bootstrap_key.as_str());
    assert!(matches!(
        original
            .execute_cold_create(&store, credentials, &custody, &ctx)
            .await,
        Err(PhaseBError::RetryAfter(_))
    ));
    let bound = store.read_executing_create(&ctx).await.unwrap().unwrap();
    assert_eq!(bound.runtime.as_ref().unwrap().runtime_id, runtime.0);
    let inventory = adapter.runtime_inventory().await.unwrap();
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].handle, runtime);
    drop(original);
    let replacement = harness.worker_with_adapter("replacement", make_adapter());
    let receipt = replacement
        .execute_cold_create(&store, credentials, &custody, &ctx)
        .await
        .unwrap();
    assert_eq!(receipt.parent.runtime, bound.runtime);
    let inventory = adapter.runtime_inventory().await.unwrap();
    assert_eq!(inventory.len(), 1);
    assert_eq!(inventory[0].handle, runtime);
    let requests = harness.backend.bootstrap_requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], requests[1]);
    if provided {
        assert_eq!(
            requests[1].1.request.credential.value.expose(),
            key.expose()
        );
    }
    assert_eq!(requests[1].1.request.install.timeout_seconds, 20);
    assert_eq!(requests[1].1.request.install.total_timeout_seconds, 30);
    assert_eq!(requests[1].1.request.default_workspace.clone_depth, 2);
    let retained = replacement
        .execute_cold_create(&store, credentials, &custody, &ctx)
        .await
        .unwrap();
    assert_eq!(
        store
            .commit_cold_create(&ctx, &custody, receipt, &at)
            .await
            .unwrap(),
        Confirmed::Applied(())
    );
    assert_eq!(
        store
            .commit_cold_create(&ctx, &custody, retained, &at)
            .await
            .unwrap(),
        Confirmed::Replayed(())
    );

    let row = database
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": ctx.sandbox_id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "active");
    assert_eq!(
        database
            .collection::<Document>("workspaces")
            .count_documents(doc! {"sandbox_id": ctx.sandbox_id.as_str(), "status": "ready"})
            .await
            .unwrap(),
        1
    );
    let debts = database.collection::<Document>(cma_service_migrations::lifecycle_v2::OUTBOX_DEBTS);
    if let Some(provider) = provider {
        assert_eq!(provider.mint_requests().len(), 1);
        assert_eq!(
            debts
                .count_documents(doc! {"sandbox_id": ctx.sandbox_id.as_str(), "status": "settled"})
                .await
                .unwrap(),
            1
        );
    } else {
        assert_eq!(
            debts
                .count_documents(doc! {"sandbox_id": ctx.sandbox_id.as_str()})
                .await
                .unwrap(),
            0
        );
    }
    assert!(harness.actions.snapshot().is_empty());
    database.drop().await.unwrap();
}
