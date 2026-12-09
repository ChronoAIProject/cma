use super::*;
use crate::store::sandboxes::sandbox_replacement_fields;
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};
use layer2_core::sandbox::Sandbox;
use std::sync::Arc;

#[test]
fn sandbox_fence_observation_matches_command_reservation_bson() {
    assert_eq!(sandbox_operation_fence(&doc! {}), Ok(0));
    assert_eq!(
        sandbox_operation_fence(&doc! {"op_lease": Bson::Null}),
        Ok(0)
    );
    for fence in [Bson::Int32(7), Bson::Int64(7)] {
        assert_eq!(
            sandbox_operation_fence(&doc! {"op_lease": {"op_fence": fence}}),
            Ok(7)
        );
    }
    for lease in [
        Bson::Boolean(false),
        Bson::Document(doc! {}),
        Bson::Document(doc! {"op_fence": 0_i32}),
        Bson::Document(doc! {"op_fence": 0_i64}),
        Bson::Document(doc! {"op_fence": -1_i64}),
        Bson::Document(doc! {"op_fence": 7.0}),
        Bson::Document(doc! {"op_fence": [7_i64]}),
    ] {
        assert_eq!(
            sandbox_operation_fence(&doc! {"op_lease": lease}),
            Err(AgentAccessError::Unavailable),
        );
    }
}

pub(in crate::store) fn pause_access_fixture(sandbox: &mut Sandbox) {
    let at = layer2_core::now_rfc3339();
    let pause = ActiveOpLease::successor(
        sandbox.operation_lease(),
        "access-fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "pause-member".into(),
        now_millis(),
    )
    .unwrap();
    sandbox.begin_pause(at.clone(), None, pause).unwrap();
    complete_fixture_pause(sandbox, at);
}

fn complete_fixture_pause(sandbox: &mut Sandbox, at: String) {
    let pause = sandbox.in_flight_operation().unwrap().clone();
    assert_eq!(pause.op_kind, MajorOpKind::PauseSandbox);
    sandbox
        .complete_lifecycle_runtime_suspension(&pause.owner_member, pause.op_fence, at)
        .unwrap();
    assert_eq!(sandbox.operation_lease(), Some(&pause));
    assert!(sandbox.in_flight_operation().is_none());
}

pub(in crate::store) async fn put_access_fixture_sandbox(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
) {
    let mut fields = sandbox_replacement_fields(sandbox).unwrap();
    fields.insert("op_lease", record_bson(&sandbox.operation_lease()).unwrap());
    let updated = store
        .sandboxes
        .update_one(doc! {"_id": sandbox.id.as_str()}, doc! {"$set": fields})
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
}

pub(in crate::store) async fn paused_fixture() -> (
    mongodb::Client,
    String,
    Arc<MongoSandboxStore>,
    AgentAccessRecord,
) {
    let (client, name, store, record) = super::super::tests::approved_fixture().await;
    store.install_sandbox_admission_routing_fixture().unwrap();
    let lease = record.lease.as_ref().unwrap();
    store.schedule_access_request_pause(lease).await.unwrap();
    let mut sandbox = store
        .get_sandbox(&record.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let current = store
        .read_access_request(&record.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        sandbox
            .in_flight_operation()
            .map(|pause| pause.op_id.as_str()),
        current.progress.pause_operation_id.as_deref(),
    );
    let at = sandbox.updated_at.clone();
    complete_fixture_pause(&mut sandbox, at);
    put_access_fixture_sandbox(&store, &sandbox).await;
    assert_eq!(store.get_sandbox(&sandbox.id).await.unwrap(), Some(sandbox));
    let record = store
        .advance_access_request(
            lease,
            AgentAccessPhase::Pausing,
            AgentAccessPhase::Granting,
            current.progress,
        )
        .await
        .unwrap();
    (client, name, store, record)
}

async fn sandbox(store: &MongoSandboxStore, record: &AgentAccessRecord) -> Sandbox {
    store
        .get_sandbox(&record.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap()
}

pub(in crate::store) async fn hot_notifying_fixture() -> (
    mongodb::Client,
    String,
    Arc<MongoSandboxStore>,
    AgentAccessRecord,
) {
    hot_notifying_fixture_with_lease(None, 0).await
}

pub(in crate::store) async fn hot_notifying_fixture_with_lease(
    retained: Option<Bson>,
    expected_fence: u64,
) -> (
    mongodb::Client,
    String,
    Arc<MongoSandboxStore>,
    AgentAccessRecord,
) {
    let (client, name, store, approved) = super::super::tests::approved_fixture().await;
    if let Some(retained) = retained {
        store
            .sandboxes
            .update_one(
                doc! {"_id": approved.requester.sandbox_id.as_str()},
                doc! {"$set": {"op_lease": retained}},
            )
            .await
            .unwrap();
    }
    let lease = approved.lease.as_ref().unwrap();
    let applied = store
        .grant_live_access_request_services(lease)
        .await
        .unwrap();
    assert_eq!(
        applied.progress.sandbox_operation_fence,
        Some(expected_fence)
    );
    let (_, mut sandbox) = store.verify_access_request_lineage(&applied).await.unwrap();
    sandbox.credential.key_generation += 1;
    let credential = sandbox.credential.current.as_mut().unwrap();
    credential.generation = sandbox.credential.key_generation;
    credential.provider_key_id = "notification-delivered-key".into();
    sandbox.validate().unwrap();
    store
        .sandboxes
        .update_one(
            doc! {"_id": sandbox.id.as_str()},
            doc! {"$set": sandbox_replacement_fields(&sandbox).unwrap()},
        )
        .await
        .unwrap();

    let mut progress = applied.progress.clone();
    progress.delivered_runtime = sandbox.runtime.clone();
    progress.delivered_credential = sandbox.credential.current.clone();
    let notifying = store
        .advance_access_request(
            lease,
            AgentAccessPhase::Updating,
            AgentAccessPhase::Notifying,
            progress,
        )
        .await
        .unwrap();
    assert_eq!(notifying.phase, AgentAccessPhase::Notifying);
    (client, name, store, notifying)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_hot_notification_captures_retained_fence_encodings() {
    for (observed, expected) in [
        (None, Some(0)),
        (Some(Bson::Null), Some(0)),
        (Some(doc! {"op_fence": 7_i32}.into()), Some(7)),
        (Some(doc! {"op_fence": 7_i64}.into()), Some(7)),
        (Some(doc! {"op_fence": 0_i64}.into()), None),
        (Some(doc! {"op_fence": [7_i64]}.into()), None),
        (Some(Bson::Boolean(false)), None),
    ] {
        let (client, name, store, approved) = super::super::tests::approved_fixture().await;
        let update = match observed {
            Some(lease) => doc! {"$set": {"op_lease": lease}},
            None => doc! {"$unset": {"op_lease": ""}},
        };
        store
            .sandboxes
            .update_one(doc! {"_id": approved.requester.sandbox_id.as_str()}, update)
            .await
            .unwrap();
        let lease = approved.lease.as_ref().unwrap();
        let result = store.grant_live_access_request_services(lease).await;
        if let Some(expected) = expected {
            let grant = result.unwrap();
            assert_eq!(grant.phase, AgentAccessPhase::Updating);
            assert_eq!(grant.progress.sandbox_operation_fence, Some(expected));
            assert_eq!(
                store.grant_live_access_request_services(lease).await,
                Ok(grant)
            );
        } else {
            assert_eq!(result, Err(AgentAccessError::NotFound));
            assert_eq!(
                store.read_access_request(&approved.id).await.unwrap(),
                Some(approved)
            );
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_notification_captures_the_proved_revive_fence() {
    let (client, name, store, mut record) = super::super::tests::approved_fixture().await;
    let mut current = sandbox(&store, &record).await;
    let approved = record.approved_services().unwrap().to_vec();
    current.credential.reaches = approved;
    let credential = current.credential.current.clone().unwrap();
    assert!(credential.generation > 0);

    let mut revive = ActiveOpLease::successor(
        None,
        "completed-revive".into(),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        now_millis(),
    )
    .unwrap();
    record.phase = AgentAccessPhase::Reviving;
    record.progress.pause_operation_id = Some("previous-pause".into());
    record.progress.revive_operation_id = Some(revive.op_id.clone());
    record.progress.grant_generation_floor = Some(credential.generation - 1);
    store
        .agent_access_requests
        .replace_one(doc! {"_id": &record.id}, document(&record).unwrap())
        .await
        .unwrap();
    let mut progress = record.progress.clone();
    progress.delivered_runtime = current.runtime.clone();
    progress.delivered_credential = Some(credential);
    let access_lease = record.lease.as_ref().unwrap();
    let expected_op_id = revive.op_id.clone();
    for (operation_id, phase) in [
        ("different-revive", OpExecPhase::Executing),
        (expected_op_id.as_str(), OpExecPhase::FencingRollback),
        (expected_op_id.as_str(), OpExecPhase::Executing),
    ] {
        revive.op_id = operation_id.into();
        revive.phase = phase;
        let mut fields = sandbox_replacement_fields(&current).unwrap();
        fields.insert("op_lease", record_bson(&revive).unwrap());
        store
            .sandboxes
            .update_one(doc! {"_id": current.id.as_str()}, doc! {"$set": fields})
            .await
            .unwrap();
        let result = store
            .advance_access_request(
                access_lease,
                AgentAccessPhase::Reviving,
                AgentAccessPhase::Notifying,
                progress.clone(),
            )
            .await;
        if operation_id == expected_op_id && phase == OpExecPhase::Executing {
            let notifying = result.unwrap();
            assert_eq!(notifying.phase, AgentAccessPhase::Notifying);
            assert_eq!(
                notifying.progress.sandbox_operation_fence,
                Some(revive.op_fence)
            );
            assert_eq!(
                store.read_access_request(&record.id).await.unwrap(),
                Some(notifying)
            );
        } else {
            assert_eq!(result, Err(AgentAccessError::Conflict));
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_access_grant_is_atomic_restart_durable_and_exactly_replayable() {
    let (client, name, store, record) = paused_fixture().await;
    let lease = record.lease.as_ref().unwrap();
    let before = sandbox(&store, &record).await;
    let count = store
        .sandbox_events(&before.id, 0, 100)
        .await
        .unwrap()
        .len();
    let granted = store.grant_access_request_services(lease).await.unwrap();
    assert_eq!(granted.phase, AgentAccessPhase::Reviving);
    let after = sandbox(&store, &record).await;
    assert_eq!(
        after.credential.effective_reaches(),
        vec![ServiceId::new("github")]
    );
    assert_eq!(
        after.credential.key_generation,
        before.credential.key_generation + 1
    );
    assert_eq!(
        granted.progress.grant_generation_floor,
        Some(after.credential.key_generation)
    );
    assert_eq!(after.revision, before.revision + 1);
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        reopened.grant_access_request_services(lease).await.unwrap(),
        granted
    );
    assert_eq!(sandbox(&reopened, &record).await, after);
    let events = reopened.sandbox_events(&before.id, 0, 100).await.unwrap();
    assert_eq!(events.len(), count + 1);
    assert!(matches!(
        events.last().unwrap().kind,
        SandboxEventKind::ServiceAccessGranted { .. }
    ));
    assert_eq!(
        reopened
            .advance_access_request(
                lease,
                AgentAccessPhase::Granting,
                AgentAccessPhase::Reviving,
                granted.progress
            )
            .await,
        Err(AgentAccessError::Invalid)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_access_grant_refuses_stale_lease_changed_pause_and_incomplete_event_log() {
    let (client, name, store, record) = paused_fixture().await;
    let before = sandbox(&store, &record).await;
    let lease = record.lease.as_ref().unwrap();
    let mut stale = lease.clone();
    stale.token = "replaced-worker".into();
    assert_eq!(
        store.grant_access_request_services(&stale).await,
        Err(AgentAccessError::Conflict)
    );
    let row = store
        .sandboxes
        .find_one(doc! {"_id":before.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let pause = retained_lifecycle_lease(&row).unwrap().unwrap();
    let changed = ActiveOpLease::successor(
        Some(&pause),
        "unrelated-pause".into(),
        MajorOpKind::PauseSandbox,
        "pause-member".into(),
        now_millis(),
    )
    .unwrap();
    store
        .sandboxes
        .update_one(
            doc! {"_id":before.id.as_str()},
            doc! {"$set":{"op_lease":record_bson(&changed).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(
        store.grant_access_request_services(lease).await,
        Err(AgentAccessError::Conflict)
    );
    let mut expected = before.clone();
    expected.hydrate_operation_lease(Some(changed));
    assert_eq!(sandbox(&store, &record).await, expected);
    assert_eq!(
        store.read_access_request(&record.id).await.unwrap(),
        Some(record.clone())
    );
    let mut rolling_back = pause.clone();
    rolling_back.phase = OpExecPhase::FencingRollback;
    store
        .sandboxes
        .update_one(
            doc! {"_id":before.id.as_str()},
            doc! {"$set":{"op_lease":record_bson(&rolling_back).unwrap()}},
        )
        .await
        .unwrap();
    assert_eq!(
        store.grant_access_request_services(lease).await,
        Err(AgentAccessError::Conflict)
    );
    expected.hydrate_operation_lease(Some(rolling_back));
    assert_eq!(sandbox(&store, &record).await, expected);
    store
        .sandboxes
        .update_one(
            doc! {"_id":before.id.as_str()},
            doc! {"$set":{"op_lease":record_bson(&pause).unwrap()}},
        )
        .await
        .unwrap();
    store
        .sandbox_events
        .delete_many(doc! {"sandbox_id":before.id.as_str()})
        .await
        .unwrap();
    assert!(store.grant_access_request_services(lease).await.is_err());
    assert_eq!(sandbox(&store, &record).await, before);
    assert_eq!(
        store.read_access_request(&record.id).await.unwrap(),
        Some(record)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_access_grant_loses_to_worker_takeover_without_partial_scope_change() {
    let (client, name, store, record) = paused_fixture().await;
    let before = sandbox(&store, &record).await;
    let lease = record.lease.as_ref().unwrap();
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    store
        .agent_access_requests
        .find_one(doc! {"_id":&record.id})
        .session(&mut session)
        .await
        .unwrap()
        .unwrap();
    store
        .release_access_request(lease, std::time::Duration::ZERO)
        .await
        .unwrap();
    let winner = store
        .claim_access_request(&lease.holder)
        .await
        .unwrap()
        .unwrap();
    let winning_lease = winner.lease.as_ref().unwrap();
    assert_eq!(winning_lease.holder, lease.holder);
    assert_ne!(winning_lease.token, lease.token);
    assert!(
        matches!(apply(&store,lease,&mut session).await,Err(Error::Driver(error)) if is_transient(&error))
    );
    let _ = session.abort_transaction().await;
    assert!(store.grant_access_request_services(lease).await.is_err());
    assert_eq!(sandbox(&store, &record).await, before);
    assert_eq!(
        store.read_access_request(&record.id).await.unwrap(),
        Some(winner.clone())
    );
    store
        .grant_access_request_services(winning_lease)
        .await
        .unwrap();
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn mongo_access_grant_existing_scope_keeps_delivered_credential_above_required_floor() {
    let (client, name, store, record) = paused_fixture().await;
    let lease = record.lease.as_ref().unwrap();
    let mut before = sandbox(&store, &record).await;
    before.credential.reaches = vec![ServiceId::new("github")];
    before.validate().unwrap();
    store
        .sandboxes
        .update_one(
            doc! {"_id":before.id.as_str()},
            doc! {"$set":sandbox_replacement_fields(&before).unwrap()},
        )
        .await
        .unwrap();
    let count = store
        .sandbox_events(&before.id, 0, 100)
        .await
        .unwrap()
        .len();
    let granted = store.grant_access_request_services(lease).await.unwrap();
    assert_eq!(granted.progress.grant_generation_floor, Some(0));
    assert!(
        before.credential.current.as_ref().unwrap().generation
            > granted.progress.grant_generation_floor.unwrap()
    );
    assert_eq!(
        store.grant_access_request_services(lease).await.unwrap(),
        granted
    );
    assert_eq!(sandbox(&store, &record).await, before);
    assert_eq!(
        store
            .sandbox_events(&before.id, 0, 100)
            .await
            .unwrap()
            .len(),
        count
    );
    client.database(&name).drop().await.unwrap();
}
