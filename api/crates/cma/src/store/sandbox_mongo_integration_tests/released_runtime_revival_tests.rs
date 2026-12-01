use super::command_ledger_tests::execution_tests::resource_execution::revival::revive_managed_sandbox;
use crate::store::MongoSandboxStore;
use crate::warm_pools::tests::runtime_pointer::released_source::{Call, ControlledSource};
use layer3_adapter::ReleasedRuntime;
use std::sync::Arc;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn command_revival_recheck_uses_the_captured_runtime() {
    let first = release(1, 'b');
    let current = release(2, 'c');
    let source = Arc::new(ControlledSource::new(first.clone()));
    source.advance_after_snapshot(current.clone());
    let (revived, original) = revive_managed_sandbox(source.clone()).await;
    assert_eq!(revived.lifecycle.home, original.lifecycle.home);
    assert_eq!(
        revived.runtime_update_request().unwrap().target_version,
        first.agent
    );
    assert_eq!(snapshot_reads(&source), [Call::Snapshot(first.revision)]);

    let (revived, _) = revive_managed_sandbox(source.clone()).await;
    assert_eq!(
        revived.runtime_update_request().unwrap().target_version,
        current.agent
    );
    assert_eq!(snapshot_reads(&source), [Call::Snapshot(current.revision)]);
}

impl MongoSandboxStore {
    pub(crate) async fn verify_op7_admission_pins_retained_image_and_followup() {
        verify_op7_admission_pins_retained_image_and_followup().await;
    }

    pub(crate) async fn verify_op6_admission_keeps_the_running_generation_and_home() {
        verify_op6_admission_keeps_the_running_generation_and_home().await;
    }
}

async fn verify_op6_admission_keeps_the_running_generation_and_home() {
    use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
    use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_transactions::ApplyError;
    use crate::store::sandbox_unpublished_recovery::mongo_integration_tests::home;
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
    use layer2_core::sandbox::SandboxStatus;
    use mongodb::bson::doc;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database_name = format!("b3_pause_admission_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &database_name)
        .await
        .unwrap();
    let mut active = active_sandbox("sandbox-retained-pause");
    active.profile.always_on = Some(true);
    active.lifecycle.home = Some(Box::new(home(&active.id)));
    let binding = active.runtime.as_mut().unwrap();
    binding.runtime_id = "agent-sandbox:member:sandbox-uid".into();
    binding.runtime_version = release(1, 'a').agent;
    store.create_sandbox(active.clone()).await.unwrap();
    let at = layer2_core::now_rfc3339();
    let request = |cause| RetainedPause {
        operation_id: "fixture-op-6",
        owner_member: "fixture-member",
        owner_epoch: 1,
        at: &at,
        cause,
        notice: None,
    };
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .stage_retained_pause(
                &mut session,
                &active,
                request(RetainedPauseCause::Inactivity { eligible_at: &at }),
            )
            .await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();

    start_transaction(&mut session).await.unwrap();
    let (pausing, lease) = match store
        .stage_retained_pause(&mut session, &active, request(RetainedPauseCause::Manual))
        .await
    {
        Ok(staged) => staged,
        Err(ApplyError::Domain(error)) => panic!("{error}"),
        Err(ApplyError::Driver(error)) => panic!("{error}"),
    };
    assert_eq!(lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.deadline_at_ms - lease.lease_until_ms, 25_000);
    assert_eq!(pausing.status, SandboxStatus::Pausing);
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(active.clone())
    );
    session.abort_transaction().await.unwrap();

    start_transaction(&mut session).await.unwrap();
    let (pausing, lease) = match store
        .stage_retained_pause(
            &mut session,
            &active,
            request(RetainedPauseCause::SpendStop),
        )
        .await
    {
        Ok(staged) => staged,
        Err(ApplyError::Domain(error)) => panic!("{error}"),
        Err(ApplyError::Driver(error)) => panic!("{error}"),
    };
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(lease.op_fence, 1);
    assert_eq!(pausing.lifecycle.home, active.lifecycle.home);
    assert_eq!(pausing.runtime, active.runtime);
    assert_eq!(pausing.profile.always_on, Some(true));
    assert_eq!(store.get_sandbox(&active.id).await.unwrap(), Some(pausing));
    let row = store
        .sandboxes
        .find_one(doc! { "_id": active.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_i64("runtime_generation").unwrap(), 1);
    assert_eq!(row.get_str("op_pause_cause").unwrap(), "spend_stop");
    client.database(&database_name).drop().await.unwrap();
}

async fn verify_op7_admission_pins_retained_image_and_followup() {
    use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
    use crate::store::sandbox_maintenance::retained_transition::tests::retained_fixture;
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use crate::store::sandbox_transactions::ApplyError;
    use layer2_core::sandbox::lifecycle::MajorOpKind;
    use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
    use layer2_core::sandbox::{SandboxReviveCause, SandboxStatus};
    use mongodb::bson::doc;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI is required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database_name = format!("b3_revive_admission_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &database_name)
        .await
        .unwrap();
    let (paused, _) = retained_fixture(&store, "sandbox-paused-update").await;
    let retained_image = &paused.retained_runtime_binding().unwrap().runtime_version;
    let target = release(1, 'b').agent;
    let at = layer2_core::now_rfc3339();
    let request = || SameImageRevive {
        operation_id: "fixture-op-7",
        owner_member: "fixture-member",
        owner_epoch: 1,
        cause: SandboxReviveCause::ExplicitRequest,
        at: &at,
        pending_followup_update: Some(&target),
    };

    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let (reviving, lease) = match store
        .admit_same_image_revive(&mut session, &paused, request())
        .await
    {
        Ok(value) => value,
        Err(ApplyError::Domain(error)) => panic!("{error}"),
        Err(ApplyError::Driver(error)) => panic!("{error}"),
    };
    assert_eq!(
        store.get_sandbox(&paused.id).await.unwrap(),
        Some(paused.clone())
    );
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.deadline_at_ms - lease.lease_until_ms, 85_000);

    let row = store
        .sandboxes
        .find_one(doc! { "_id": paused.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("runtime_image").unwrap(), retained_image);
    assert_eq!(row.get_str("pending_followup_update").unwrap(), target);
    assert_eq!(
        row.get_i64("runtime_generation").unwrap() as u64,
        paused.lifecycle.runtime_generation_high_water + 1,
    );
    assert_eq!(reviving.status, SandboxStatus::Reviving);
    assert_eq!(reviving.lifecycle.home, paused.lifecycle.home);
    assert_eq!(reviving.profile, paused.profile);
    assert!(reviving.runtime_update_request().is_none());
    assert_eq!(
        store.get_sandbox(&paused.id).await.unwrap(),
        Some(reviving.clone())
    );

    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .admit_same_image_revive(&mut session, &paused, request())
            .await,
        Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(store.get_sandbox(&paused.id).await.unwrap(), Some(reviving));
    client.database(&database_name).drop().await.unwrap();
}

fn release(revision: u64, digest: char) -> ReleasedRuntime {
    ReleasedRuntime {
        lane_revisions: None,
        revision,
        agent: format!(
            "registry.example/runtime@sha256:{}",
            digest.to_string().repeat(64)
        ),
        machine: None,
    }
}

fn snapshot_reads(source: &ControlledSource) -> Vec<Call> {
    source
        .take_calls()
        .into_iter()
        .filter(|call| matches!(call, Call::Snapshot(_)))
        .collect()
}
