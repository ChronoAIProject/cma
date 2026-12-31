//! A consented revival cannot supersede a newer owner lifecycle or worker lease.
use super::*;
use crate::store::agent_access_requests::tests::approved_fixture;
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use crate::store::sandboxes::sandbox_replacement_fields;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStore};
use layer2_core::sandbox::Sandbox;
use std::sync::Arc;

pub(super) async fn approved_with_native_home() -> (
    mongodb::Client,
    String,
    Arc<MongoSandboxStore>,
    AgentAccessRecord,
) {
    let (client, name, store, mut approved) = approved_fixture().await;
    if store.sandbox_admission_routing().is_none() {
        store.install_sandbox_admission_routing_fixture().unwrap();
    }
    let mut sandbox = parent(&store, &approved).await;
    let home = native_home(&sandbox.id);
    let runtime = sandbox.runtime.as_mut().unwrap();
    runtime.runtime_version = home
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .uri
        .clone();
    runtime.boot_id.get_or_insert_with(|| "a".repeat(32));
    sandbox.lifecycle.runtime_generation_high_water = runtime.provision_generation.unwrap();
    approved.requester.runtime = runtime.clone();
    sandbox.lifecycle.home = Some(Box::new(home));
    save_parent(&store, &sandbox).await;
    let updated = store
        .agent_access_requests
        .replace_one(
            doc! {"_id": &approved.id},
            access::document(&approved).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    (client, name, store, approved)
}

pub(super) async fn finish_pause_and_grant(
    store: &MongoSandboxStore,
    approved: &AgentAccessRecord,
) -> AgentAccessRecord {
    let lease = approved.lease.as_ref().unwrap();
    assert_eq!(
        store.schedule_access_request_pause(lease).await.unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    let mut sandbox = parent(store, approved).await;
    assert_eq!(sandbox.status, SandboxStatus::Pausing);
    let paused = store
        .read_access_request(&approved.id)
        .await
        .unwrap()
        .unwrap();
    let admitted = sandbox.operation_lease().unwrap();
    assert_eq!(admitted.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(admitted.owner_member, "fixture-member");
    assert_eq!(
        paused.progress.pause_operation_id.as_deref(),
        Some(admitted.op_id.as_str())
    );
    sandbox.status = SandboxStatus::Paused;
    sandbox.lifecycle.suspended_runtime = sandbox.runtime.take().map(Box::new);
    sandbox.work.settle(layer2_core::now_rfc3339());
    sandbox.revision += 1;
    save_parent(store, &sandbox).await;
    store
        .advance_access_request(
            lease,
            AgentAccessPhase::Pausing,
            AgentAccessPhase::Granting,
            paused.progress,
        )
        .await
        .unwrap();
    store.grant_access_request_services(lease).await.unwrap()
}

async fn granted_fixture() -> (
    mongodb::Client,
    String,
    Arc<MongoSandboxStore>,
    AgentAccessRecord,
) {
    let (client, name, store, approved) = approved_with_native_home().await;
    let granted = finish_pause_and_grant(&store, &approved).await;
    (client, name, store, granted)
}

async fn parent(store: &MongoSandboxStore, record: &AgentAccessRecord) -> Sandbox {
    store
        .get_sandbox(&record.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap()
}

pub(super) async fn save_parent(store: &MongoSandboxStore, sandbox: &Sandbox) {
    sandbox.validate().unwrap();
    let mut fields = sandbox_replacement_fields(sandbox).unwrap();
    fields.insert("owner_epoch", 1_i64);
    if let Some(lease) = sandbox.operation_lease() {
        fields.insert(
            "op_lease",
            mongodb::bson::serialize_to_document(lease).unwrap(),
        );
    }
    let updated = store
        .sandboxes
        .update_one(doc! {"_id": sandbox.id.as_str()}, doc! {"$set": fields})
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
}

pub(super) fn finish_revival(sandbox: &mut Sandbox) {
    assert_eq!(sandbox.status, SandboxStatus::Reviving);
    assert_eq!(
        sandbox.operation_lease().unwrap().op_kind,
        MajorOpKind::ReviveSandbox
    );
    let mut runtime = *sandbox.lifecycle.suspended_runtime.take().unwrap();
    runtime.provision_generation = Some(sandbox.lifecycle.runtime_generation_high_water);
    runtime.boot_id = Some("b".repeat(32));
    sandbox.runtime = Some(runtime);
    sandbox.status = SandboxStatus::Active;
    sandbox.lifecycle.home_recovery = None;
    sandbox.lifecycle.paused_notice = None;
    sandbox.work.settle(layer2_core::now_rfc3339());
    sandbox.revision += 1;
}

fn successor(sandbox: &Sandbox, kind: MajorOpKind) -> ActiveOpLease {
    let retained = sandbox.operation_lease().unwrap();
    ActiveOpLease::successor(
        Some(retained),
        "later-owner-action".into(),
        kind,
        retained.owner_member.clone(),
        DateTime::now().timestamp_millis(),
    )
    .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn consented_revival_records_operation_atomically_and_replays_only_its_own_completion() {
    let (client, name, store, record) = granted_fixture().await;
    let lease = record.lease.as_ref().unwrap();
    let before = parent(&store, &record).await;
    let count = store
        .sandbox_events(&before.id, 0, 100)
        .await
        .unwrap()
        .len();
    assert_eq!(
        store.schedule_access_request_revival(lease).await.unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    let reviving = parent(&store, &record).await;
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    assert_eq!(reviving.revision, before.revision + 1);
    let saved = store
        .read_access_request(&record.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.phase, AgentAccessPhase::Reviving);
    let admitted = reviving.in_flight_operation().unwrap().clone();
    assert_eq!(admitted.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(admitted.phase, OpExecPhase::Executing);
    assert_eq!(
        saved.progress.revive_operation_id.as_deref(),
        Some(admitted.op_id.as_str())
    );
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        reopened
            .schedule_access_request_revival(lease)
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::AlreadyScheduled
    );
    assert_eq!(parent(&reopened, &record).await, reviving);
    assert_eq!(
        reopened
            .sandbox_events(&before.id, 0, 100)
            .await
            .unwrap()
            .len(),
        count + 1
    );
    assert_eq!(
        reopened.read_access_request(&record.id).await.unwrap(),
        Some(saved)
    );

    let mut active = reviving;
    finish_revival(&mut active);
    save_parent(&store, &active).await;
    assert_eq!(
        parent(&store, &record).await.operation_lease(),
        Some(&admitted)
    );
    assert_eq!(
        store.schedule_access_request_revival(lease).await.unwrap(),
        SandboxMaintenanceOutcome::AlreadyScheduled
    );
    // A later independently completed revive has the same status but a new authority.
    let newer = successor(&active, MajorOpKind::ReviveSandbox);
    active.hydrate_operation_lease(Some(newer));
    active.revision += 1;
    save_parent(&store, &active).await;
    assert_eq!(
        store.schedule_access_request_revival(lease).await,
        Err(AgentAccessError::Conflict)
    );
    assert_eq!(parent(&store, &record).await, active);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn consented_revival_refuses_replaced_lease_conversation_and_newer_pause_without_effects() {
    let (client, name, store, record) = granted_fixture().await;
    let lease = record.lease.as_ref().unwrap();
    let before = parent(&store, &record).await;
    let mut stale = lease.clone();
    stale.token = "newer-worker".into();
    assert_eq!(
        store.schedule_access_request_revival(&stale).await,
        Err(AgentAccessError::Conflict)
    );
    let mut later_pause = before.clone();
    let newer = successor(&later_pause, MajorOpKind::PauseSandbox);
    later_pause.hydrate_operation_lease(Some(newer));
    later_pause.revision += 1;
    save_parent(&store, &later_pause).await;
    assert_eq!(
        store.schedule_access_request_revival(lease).await,
        Err(AgentAccessError::Conflict)
    );
    assert_eq!(parent(&store, &record).await, later_pause);
    save_parent(&store, &before).await;
    store
        .agents
        .update_one(
            doc! {"_id":record.requester.agent_id.as_str()},
            doc! {"$set":{"record.conversation.conversation_id":"replaced-native-conversation"}},
        )
        .await
        .unwrap();
    assert!(store.schedule_access_request_revival(lease).await.is_err());
    assert_eq!(parent(&store, &record).await, before);
    assert_eq!(
        store.read_access_request(&record.id).await.unwrap(),
        Some(record)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn consented_revival_snapshot_loses_to_worker_takeover_and_manual_lifecycle() {
    for manual_lifecycle in [false, true] {
        let (client, name, store, record) = granted_fixture().await;
        let lease = record.lease.as_ref().unwrap();
        let before = parent(&store, &record).await;
        let mut session = client.start_session().await.unwrap();
        start_transaction(&mut session).await.unwrap();
        store
            .agent_access_requests
            .find_one(doc! {"_id":&record.id})
            .session(&mut session)
            .await
            .unwrap()
            .unwrap();
        if manual_lifecycle {
            let mut manual = before.clone();
            let newer = successor(&manual, MajorOpKind::ReviveSandbox);
            manual
                .begin_revive(layer2_core::now_rfc3339(), newer)
                .unwrap();
            save_parent(&store, &manual).await;
        } else {
            store
                .release_access_request(lease, std::time::Duration::ZERO)
                .await
                .unwrap();
            store
                .claim_access_request("newer-worker")
                .await
                .unwrap()
                .unwrap();
        }
        let attempted = apply(&store, lease, Action::Revive, None, &mut session).await;
        assert!(matches!(attempted, Err(error) if error.transient()));
        let _ = session.abort_transaction().await;
        assert_eq!(
            store.schedule_access_request_revival(lease).await,
            Err(AgentAccessError::Conflict)
        );
        let saved = store
            .read_access_request(&record.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved.phase, AgentAccessPhase::Reviving);
        assert!(saved.progress.revive_operation_id.is_none());
        if !manual_lifecycle {
            assert_eq!(parent(&store, &record).await, before);
        }
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn consented_revival_retries_transient_writes_and_reconciles_ambiguous_commit_once() {
    let uri =
        std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("failpoint replica set required");
    for ambiguous in [false, true] {
        let (client, name, original, record) = granted_fixture().await;
        let app_name = format!("cma-consented-revive-{}", uuid::Uuid::new_v4().simple());
        let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(app_name.clone());
        let named_client = mongodb::Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&named_client, &name).await.unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let before = parent(&original, &record).await;
        let count = original
            .sandbox_events(&before.id, 0, 100)
            .await
            .unwrap()
            .len();
        let (times, data) = if ambiguous {
            (
                5_i32,
                doc! {"failCommands":["commitTransaction"],"appName":&app_name,
                "writeConcernError":{"code":50_i32,"codeName":"MaxTimeMSExpired","errmsg":"injected ambiguous consented revival"}},
            )
        } else {
            (
                1_i32,
                doc! {"failCommands":["update"],"appName":&app_name,"errorCode":112_i32,"errorLabels":["TransientTransactionError"]},
            )
        };
        named_client
            .database("admin")
            .run_command(
                doc! {"configureFailPoint":"failCommand","mode":{"times":times},"data":data},
            )
            .await
            .unwrap();
        let result = store
            .schedule_access_request_revival(record.lease.as_ref().unwrap())
            .await;
        named_client
            .database("admin")
            .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
            .await
            .unwrap();
        assert_eq!(result.unwrap(), SandboxMaintenanceOutcome::Scheduled);
        let saved = store
            .read_access_request(&record.id)
            .await
            .unwrap()
            .unwrap();
        assert!(saved.progress.revive_operation_id.is_some());
        assert_eq!(parent(&store, &record).await.revision, before.revision + 1);
        assert_eq!(
            store
                .sandbox_events(&before.id, 0, 100)
                .await
                .unwrap()
                .len(),
            count + 1
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn consented_revival_requires_fresh_standing_and_replays_exact_operation() {
    use crate::store::sandbox_mongo::runtime_credit_fixture::FreshRuntimeStanding;
    use cma_core_store::credit_standing::CreditAdmission;

    let (client, name, store, record) = granted_fixture().await;
    let lease = record.lease.as_ref().unwrap();
    let original = parent(&store, &record).await;
    let events = store.sandbox_events(&original.id, 0, 100).await.unwrap();
    let standing = Arc::new(FreshRuntimeStanding::new(CreditAdmission::Restricted));
    store.install_credit_standing(standing.clone()).unwrap();
    let mut stale = lease.clone();
    stale.token = "stale-token".into();
    assert_eq!(
        store.schedule_access_request_revival(&stale).await,
        Err(AgentAccessError::Conflict)
    );
    assert!(standing.calls().is_empty());

    assert_eq!(
        store.schedule_access_request_revival(lease).await,
        Err(AgentAccessError::Unavailable)
    );
    assert_eq!(parent(&store, &record).await, original);
    assert_eq!(
        store.read_access_request(&record.id).await.unwrap(),
        Some(record.clone())
    );
    assert_eq!(
        store.sandbox_events(&original.id, 0, 100).await.unwrap(),
        events
    );

    standing.set(CreditAdmission::Allowed);
    assert_eq!(
        store.schedule_access_request_revival(lease).await.unwrap(),
        SandboxMaintenanceOutcome::Scheduled
    );
    let revived = parent(&store, &record).await;
    let recorded = store
        .read_access_request(&record.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(revived.status, SandboxStatus::Reviving);
    assert_eq!(
        recorded.progress.revive_operation_id.as_deref(),
        revived
            .in_flight_operation()
            .map(|operation| operation.op_id.as_str())
    );
    let calls = ["preflight", "session", "preflight", "session"].map(|phase| (phase, original.owner.clone()));
    assert_eq!(standing.calls(), calls);

    standing.set(CreditAdmission::Restricted);
    assert_eq!(
        store.schedule_access_request_revival(lease).await.unwrap(),
        SandboxMaintenanceOutcome::AlreadyScheduled
    );
    assert_eq!(parent(&store, &record).await, revived);
    assert_eq!(
        store.read_access_request(&record.id).await.unwrap(),
        Some(recorded)
    );
    assert_eq!(standing.calls(), calls);
    client.database(&name).drop().await.unwrap();
}
