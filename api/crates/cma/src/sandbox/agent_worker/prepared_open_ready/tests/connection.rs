//! Exercise the handoff after the atomic Ready commit, including races and recovery.
use super::*;
use mongodb::bson;

mod capacity_tests;

async fn ready_connection(
    prompt: Option<&str>,
) -> (Arc<ScopedStartupFixture>, Agent, LiveAgentTarget) {
    let fixture = scoped_startup().await;
    let agent = fixture.admit("prepared-connection", prompt).await;
    assert_eq!(
        fixture.run_startup(&agent.id).await,
        ScheduleOutcome::Completed
    );
    let ready = fixture.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let target = LiveAgentTarget {
        agent_id: ready.id.clone(),
        conversation_id: ready.conversation.conversation_id.clone().unwrap(),
        runtime_generation: ready.conversation.runtime_generation.unwrap(),
    };
    assert!(fixture.is_attached(&target));
    (fixture, ready, target)
}

fn at() -> SystemTime {
    SystemTime::UNIX_EPOCH
        + std::time::Duration::from_secs(
            layer2_core::seconds_from_rfc3339("2026-09-05T00:00:00Z").unwrap(),
        )
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_claims_new_authority_and_preserves_queued_first_message() {
    let (fixture, ready, target) = ready_connection(Some("first prompt")).await;
    let command = fixture.command(&ready).await.unwrap();
    assert_eq!(command.get_str("status").unwrap(), "queued");
    let authority = fixture.authority(&ready).await;
    let original = fixture
        .store()
        .read_runtime_attachment(&authority.token, None)
        .await
        .unwrap()
        .unwrap()
        .attachment;
    fixture.detach(&authority);
    assert!(!fixture.is_attached(&target));
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(fixture.is_attached(&target));

    let current = fixture.stored(&ready.id).await;
    assert!(current.operation_lease().is_none());
    assert_eq!(current, ready);
    assert_eq!(fixture.command(&ready).await.unwrap(), command);
    assert_eq!(
        fixture
            .store()
            .read_runtime_attachment(&authority.token, None)
            .await
            .unwrap()
            .unwrap()
            .attachment,
        original
    );
    assert_eq!(fixture.open_calls(), 1);
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_changed_observation_cannot_publish_staged_channel() {
    let (fixture, ready, target) = ready_connection(None).await;
    let authority = fixture.authority(&ready).await;
    fixture.detach(&authority);
    let row = startup_row(&fixture, &ready.id).await;
    let original = row.get_document("runtime_attachment").unwrap();
    let collection = fixture.database.collection::<Document>("agents");
    let filter = doc! { "_id": ready.id.as_str() };
    let different_boot = if original.get_str("boot_id").unwrap() == "d".repeat(32) {
        "a".repeat(32)
    } else {
        "d".repeat(32)
    };
    for (field, value) in [
        (
            "runtime_attachment.boot_id",
            bson::Bson::String(different_boot),
        ),
        (
            "runtime_attachment.provision_generation",
            bson::Bson::Int64(99),
        ),
        (
            "runtime_attachment.conversation_id",
            bson::Bson::String("another-conversation".into()),
        ),
    ] {
        assert_eq!(
            collection
                .update_one(filter.clone(), doc! { "$set": { field: value } })
                .await
                .unwrap()
                .modified_count,
            1
        );
        assert!(
            fixture
                .store()
                .read_runtime_attachment(&authority.token, None)
                .await
                .unwrap()
                .is_none(),
            "{field}"
        );
        assert_eq!(fixture.reconcile_connections().await, 0, "{field}");
        assert!(!fixture.is_attached(&target), "{field}");
        assert_eq!(fixture.stored(&ready.id).await, ready);
        collection
            .update_one(
                filter.clone(),
                doc! { "$set": { "runtime_attachment": original } },
            )
            .await
            .unwrap();
    }
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(fixture.is_attached(&target));
    assert_eq!(fixture.open_calls(), 1);
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_does_not_steal_another_workers_claim() {
    use crate::store::agent_ownership::MongoAgentOwnership;
    use layer2_core::agent_ownership::{
        AgentPlacementTarget, Member, OwnershipCoordinator, PROTOCOL_VERSION,
    };

    let (fixture, ready, target) = ready_connection(None).await;
    let incumbent = fixture.authority(&ready).await;
    fixture.detach(&incumbent);
    let owners = Arc::new(
        MongoAgentOwnership::open(fixture.database.client(), fixture.database.name())
            .await
            .unwrap(),
    );
    let competitor = OwnershipCoordinator::register(
        owners,
        Member {
            instance_id: "fixture-competitor".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://competitor.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: 1,
        },
    )
    .await
    .unwrap();
    let placement = AgentPlacementTarget {
        agent_id: ready.id.clone(),
        sandbox_id: ready.sandbox_id.clone(),
    };
    assert!(competitor
        .acquire_target(&placement)
        .await
        .unwrap()
        .is_none());
    assert!(incumbent.is_current());
    assert!(!fixture.is_attached(&target));
    assert_eq!(fixture.stored(&ready.id).await, ready);
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(fixture.is_attached(&target));
    assert_eq!(fixture.open_calls(), 1);
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_parent_pause_keeps_full_inspection_pending() {
    use layer2_core::sandbox::store::{SandboxLifecycleCommand, SandboxLifecycleCommandStore};

    let (fixture, ready, target) = ready_connection(None).await;
    let authority = fixture.authority(&ready).await;
    fixture.detach(&authority);
    // Pause admits a numbered Sandbox operation under lifecycle placement.
    if fixture.store().sandbox_admission_routing().is_none() {
        fixture
            .store()
            .install_sandbox_admission_routing_fixture()
            .unwrap();
    }
    fixture
        .store()
        .schedule_sandbox_lifecycle(SandboxLifecycleCommand::pause(
            ready.sandbox_id.clone(),
            ready.owner.clone(),
            layer2_core::now_rfc3339(),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(fixture.reconcile_connections().await, 0);
    assert!(!fixture.is_attached(&target));
    let current = fixture.stored(&ready.id).await;
    assert_eq!(
        current.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    assert_eq!(
        current.conversation.runtime_generation,
        ready.conversation.runtime_generation
    );
    assert!(current.operation_lease().is_none());
    assert!(fixture
        .store()
        .read_runtime_attachment(&authority.token, None)
        .await
        .unwrap()
        .is_none());
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_missing_local_stream_uses_normal_recovery() {
    let (fixture, ready, target) = ready_connection(None).await;
    let authority = fixture.authority(&ready).await;
    let before = startup_row(&fixture, &ready.id).await;
    fixture.detach(&authority);
    assert!(!fixture.is_attached(&target));
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(fixture.is_attached(&target));
    let after = startup_row(&fixture, &ready.id).await;
    assert_eq!(
        after.get("runtime_attachment"),
        before.get("runtime_attachment")
    );
    assert_eq!(
        after.get("startup_ready_receipt"),
        before.get("startup_ready_receipt")
    );
    assert_eq!(fixture.stored(&ready.id).await, ready);
    assert_eq!(fixture.open_calls(), 1);
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_changed_settings_or_open_receipt_uses_fresh_recovery() {
    let (fixture, ready, target) = ready_connection(None).await;
    let authority = fixture.authority(&ready).await;
    fixture.detach(&authority);

    let mut edited = ready.clone();
    edited.conversation.settings = Some(ready.settings());
    edited.revision += 1;
    // Preserve the authenticated Open while replacing the stored conversation settings.
    let collection = fixture.database.collection::<Document>("agents");
    let filter = doc! { "_id": ready.id.as_str() };
    assert_eq!(
        collection
            .update_one(
                filter.clone(),
                doc! { "$set": {
                    "record": mongodb::bson::serialize_to_document(&edited).unwrap(),
                    "revision": i64::try_from(edited.revision).unwrap(),
                }}
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    let inspections = fixture.runtime_status_calls().await;
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert_eq!(fixture.runtime_status_calls().await, inspections + 1);
    assert!(fixture.is_attached(&target));
    assert_eq!(fixture.stored(&ready.id).await, edited);

    fixture.detach(&authority);
    let attachment = startup_row(&fixture, &ready.id).await;
    let original = attachment.get_document("runtime_attachment").unwrap();
    let fake_key = if original.get_str("rt_op_id").unwrap() == "d".repeat(64) {
        "c".repeat(64)
    } else {
        "d".repeat(64)
    };
    assert_eq!(
        collection
            .update_one(
                filter.clone(),
                doc! { "$set": {
                    "runtime_attachment.rt_op_id": fake_key,
                }}
            )
            .await
            .unwrap()
            .modified_count,
        1
    );
    assert_eq!(fixture.reconcile_connections().await, 0);
    assert!(!fixture.is_attached(&target));
    assert_eq!(fixture.stored(&ready.id).await, edited);
    assert_eq!(fixture.open_calls(), 1);
    collection
        .update_one(filter, doc! { "$set": { "runtime_attachment": original } })
        .await
        .unwrap();
    assert_eq!(fixture.reconcile_connections().await, 1);
    assert!(fixture.is_attached(&target));
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_replaced_channel_nonce_cannot_reuse_original_observation() {
    let (fixture, ready, target) = ready_connection(None).await;
    let authority = fixture.authority(&ready).await;
    let witness = fixture
        .store()
        .read_runtime_attachment(&authority.token, None)
        .await
        .unwrap()
        .unwrap();
    let staged = Arc::new(LiveAgentRegistry::default());
    let updates = DurableAgentUpdateRecorder::new(Arc::new(fixture.store().clone()));
    let stage = || {
        let (sender, receiver) = tokio::sync::mpsc::channel(4);
        let attachment = staged
            .attach(
                ready.id.clone(),
                target.conversation_id.clone(),
                target.runtime_generation,
                witness.attachment.authority_fence,
                ready.capabilities.clone(),
                ConversationInputSender::spawn(4, |_| async { Ok(()) }),
                receiver,
                updates.clone(),
            )
            .unwrap();
        (sender, attachment)
    };
    let (_original_updates, original) = stage();
    staged.rollback(&original);
    let (_replacement_updates, replacement) = stage();
    assert_ne!(replacement.identity().nonce, original.identity().nonce);
    assert!(staged.publish_and_activate(&original).is_err());
    assert!(!staged.target_is_attached(&target));
    staged.publish_and_activate(&replacement).unwrap();
    assert!(staged.target_is_attached(&target));
    assert_eq!(fixture.stored(&ready.id).await, ready);
    assert_eq!(fixture.open_calls(), 1);
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_executes_concurrent_stop_instead_of_stranding_its_lease() {
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{AgentControlStore, AgentControlTarget, AgentStopRequest};

    let (fixture, ready, target) = ready_connection(Some("retained input")).await;
    let authority = fixture.authority(&ready).await;
    fixture.detach(&authority);
    fixture
        .store()
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: layer2_core::sandbox::AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let stopping = fixture.stored(&ready.id).await;
    let pending = fixture.admitted_lease(&ready.id).await;
    assert_eq!(pending.op_kind, MajorOpKind::StopAgent);
    assert_eq!(fixture.reconcile_connections().await, 0);
    assert!(!fixture.is_attached(&target));
    assert_eq!(fixture.stored(&ready.id).await, stopping);
    assert_eq!(fixture.admitted_lease(&ready.id).await, pending);
    assert_eq!(fixture.open_calls(), 1);
    fixture.database.clone().drop().await.unwrap();
}
