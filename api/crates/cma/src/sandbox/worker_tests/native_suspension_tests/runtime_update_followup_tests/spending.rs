use std::time::SystemTime;

use super::*;

pub(super) async fn assert_blocks_paid_rollback(
    worker: &SandboxWorker,
    store: &MongoSandboxStore,
    fencing: &OperationContext,
    effects: &UpdateEffects,
    adapter: &UpdateRuntime,
    standing: &ImageUpdateStanding,
) {
    let id = &fencing.sandbox_id;
    let before = store.get_sandbox(id).await.unwrap().unwrap();
    let launches = adapter.mutations().1;
    assert_eq!(
        execute_fixture_update(worker, store, fencing, effects)
            .await
            .unwrap(),
        Outcome::AwaitingQuiescence
    );
    let held = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(adapter.mutations().1, launches);
    standing.assert_restricted(5).await;
    assert_eq!(held.status, SandboxStatus::Rotating);
    assert_eq!(held.lifecycle.home, before.lifecycle.home);
    assert_eq!(
        held.lifecycle.financial_hold,
        before.lifecycle.financial_hold
    );
    assert_eq!(
        held.in_flight_operation().unwrap().op_id,
        fencing.lease.op_id
    );
}

pub(super) async fn assert_restriction_blocks_followup(
    store: &Arc<MongoSandboxStore>,
    active: &Sandbox,
    request: SandboxImageRotationRequest,
) {
    use crate::sandbox::funding::lifecycle::LifecycleControl;
    use layer2_core::sandbox::financial_admission::{
        hold::{DesiredHold, FundingControl, HoldReason, HoldResult},
        RestrictionReason,
    };

    let fixture = eligible_observation(active, 5);
    let intent = HoldIntent::for_observation(
        active,
        &HoldStanding {
            owner: &active.owner,
            account_ref: &fixture.account_ref,
            standing_revision: fixture.standing_revision,
            policy_version: &fixture.policy_version,
            valid_until_ms: fixture.valid_until_ms,
            restriction: Some(RestrictionReason::BufferExceeded),
        },
    )
    .unwrap();
    assert_eq!(
        (intent.desired, intent.reason),
        (DesiredHold::Restricted, HoldReason::BufferExceeded)
    );
    let expected_operation = intent.delivery_key().unwrap().to_string();
    let restricted = store
        .apply_financial_hold(
            intent.clone(),
            u64::try_from(
                SystemTime::now()
                    .duration_since(SystemTime::UNIX_EPOCH)
                    .unwrap()
                    .as_millis(),
            )
            .unwrap(),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(restricted.has_financial_hold());
    assert_eq!(
        restricted.pending_followup_update(),
        active.pending_followup_update()
    );
    assert_eq!(
        store
            .schedule_image_rotation(request.clone())
            .await
            .unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );
    assert_eq!(
        store.get_sandbox(&active.id).await.unwrap(),
        Some(restricted)
    );
    assert_eq!(
        LifecycleControl(store.clone())
            .reconcile_financial_hold(intent.clone())
            .await,
        HoldResult::Accepted {
            operation_id: expected_operation.clone()
        }
    );
    assert_eq!(
        store.schedule_image_rotation(request).await.unwrap(),
        SandboxMaintenanceOutcome::NotEligible
    );
    let held = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(held.status, SandboxStatus::Pausing);
    assert!(held.pending_followup_update().is_none());
    assert_eq!(
        held.open_runtime_update_request(),
        active.open_runtime_update_request()
    );
    assert_eq!(
        held.lifecycle.financial_hold.as_ref().unwrap().intent(),
        &intent
    );
    assert_eq!(
        held.in_flight_operation().unwrap().op_id,
        expected_operation
    );
    assert_eq!(held.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        held.lifecycle.runtime_generation_high_water,
        active.lifecycle.runtime_generation_high_water
    );
}
