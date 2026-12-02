use super::*;
use layer2_core::sandbox::{SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn runtime_update_rollback_marker_publishes_failure_and_replays() {
    exercise_failure_marker(false).await;
    exercise_failure_marker(true).await;
}

async fn exercise_failure_marker(legacy: bool) {
    let (client, name, store) = database().await;
    let image = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (_, old) = store.seed_active_image_update_fixture(&image).await;
    let (mut current, target) = store.read_image_update_target(&old).await.unwrap().unwrap();
    current.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: current.updated_at.clone(),
        observed_version: target.original.runtime_version.clone(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: image,
            requested_at: current.updated_at.clone(),
            automatic: false,
            started_at: Some(current.updated_at.clone()),
            completed_at: None,
            failure: None,
            retained_transition: None,
        }),
    });
    current.validate().unwrap();
    let id = doc! {"_id": current.id.as_str()};
    let cause = RollbackCause::EffectRefused;
    let mut update = doc! {
        "record.lifecycle.runtime_update": mongodb::bson::serialize_to_bson(&current.lifecycle.runtime_update).unwrap()
    };
    let mut old = old;
    if legacy {
        old.lease.phase = OpExecPhase::FencingRollback;
        update.insert("op_lease.phase", "fencing_rollback");
        update.insert(
            "op_rollback_cause",
            mongodb::bson::serialize_to_bson(&cause).unwrap(),
        );
    }
    assert_eq!(
        store
            .sandboxes
            .update_one(id.clone(), doc! {"$set": update})
            .await
            .unwrap()
            .matched_count,
        1
    );
    let ctx = store.take_over_image_update_fixture(&old).await;
    let phases = store.sandbox_phases("rotating");
    let before = store.sandboxes.find_one(id.clone()).await.unwrap().unwrap();
    let mut foreign = ctx.clone();
    foreign.lease.op_id.push_str("-other");
    for (request, expected) in [
        (&old, Confirmed::StaleFence),
        (&foreign, Confirmed::Superseded),
    ] {
        assert_eq!(
            phases
                .mark_fencing_rollback(request, Some(cause))
                .await
                .unwrap(),
            expected
        );
        assert_eq!(
            store.sandboxes.find_one(id.clone()).await.unwrap(),
            Some(before.clone())
        );
    }
    assert_eq!(
        phases
            .mark_fencing_rollback(&ctx, (!legacy).then_some(cause))
            .await
            .unwrap(),
        Confirmed::Applied(cause)
    );
    let persisted = store.get_sandbox(&current.id).await.unwrap().unwrap();
    let mut rollback = ctx.lease.clone();
    rollback.phase = OpExecPhase::FencingRollback;
    assert_eq!(persisted.in_flight_operation(), Some(&rollback));
    assert_eq!(persisted.revision, current.revision + 1);
    assert_eq!(persisted.status, SandboxStatus::Rotating);
    assert_eq!(persisted.runtime, current.runtime);
    assert_eq!(persisted.lifecycle.home, current.lifecycle.home);
    let state = persisted.lifecycle.runtime_update.as_ref().unwrap();
    assert_eq!(state.observed_version, target.original.runtime_version);
    let request = state.request.as_ref().unwrap();
    assert_eq!(
        request.failure.as_ref().unwrap().class,
        "terminal_validation"
    );
    assert!(request.completed_at.is_none());
    let after = store.sandboxes.find_one(id.clone()).await.unwrap().unwrap();
    assert_eq!(
        phases
            .mark_fencing_rollback(&ctx, Some(RollbackCause::Deadline))
            .await
            .unwrap(),
        Confirmed::Replayed(cause)
    );
    assert_eq!(store.sandboxes.find_one(id).await.unwrap(), Some(after));
    client.database(&name).drop().await.unwrap();
}
