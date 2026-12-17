use std::sync::Arc;

use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::lifecycle_test_support::NOW;
use super::runtime_update_lifecycle_tests::{admit, image, pause, successor};
use super::runtime_update_test_support::native;
use super::store::{
    apply_image_rotation, InMemorySandboxStore, SandboxImageRotationRequest,
    SandboxMaintenanceApplication, SandboxMaintenanceOutcome, SandboxStore,
};
use super::{
    Sandbox, SandboxRuntimeUpdateError, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateService,
    SandboxRuntimeUpdateState, SandboxStatus, TypedFailure,
};
use crate::{Authorization, Caller, Capability};

const LATER: &str = "2026-09-05T00:05:00Z";

fn failure() -> TypedFailure {
    TypedFailure {
        class: "terminal_validation".into(),
        detail: "the runtime image update was refused".into(),
    }
}

fn rolled_back(paused: bool, durable: bool) -> Sandbox {
    let mut value = native();
    let original = value.runtime.as_ref().unwrap().runtime_version.clone();
    admit(&mut value);
    let lease = value.in_flight_operation().unwrap().clone();
    value
        .park_failed_runtime_update(failure(), &lease, NOW.into())
        .unwrap();
    if paused {
        value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
    } else {
        value.lifecycle.home_recovery = None;
    }
    value
        .transition(
            if paused {
                SandboxStatus::Paused
            } else {
                SandboxStatus::Active
            },
            LATER.into(),
            None,
        )
        .unwrap();
    let state = value.lifecycle.runtime_update.as_mut().unwrap();
    state.observed_version = original;
    if durable {
        state.request.as_mut().unwrap().failed_at = Some(LATER.into());
    } else {
        value.lifecycle.settled_rollback_update = true;
    }
    value.lifecycle.rollback_image = None;
    value.validate().unwrap();
    value
}

#[test]
fn failed_at_validation_matrix_enforces_terminal_failure_invariants() {
    let open = SandboxRuntimeUpdateRequest {
        target_version: image('b'),
        requested_at: NOW.into(),
        automatic: false,
        started_at: Some(NOW.into()),
        completed_at: None,
        failed_at: None,
        failure: None,
        retained_transition: None,
    };
    assert!(!open.is_terminal());

    let mut completed = open.clone();
    completed.completed_at = Some(LATER.into());
    assert!(completed.is_terminal());

    let mut failed = open.clone();
    failed.failure = Some(failure());
    failed.failed_at = Some(LATER.into());
    assert!(failed.is_terminal());

    // Valid durable failed outcome on Active and Paused, with serde skipping settled_rollback_update.
    for paused in [false, true] {
        let sandbox = rolled_back(paused, true);
        sandbox.validate().unwrap();
        let encoded = serde_json::to_value(&sandbox.lifecycle).unwrap();
        assert_eq!(encoded["runtime_update"]["request"]["failed_at"], LATER);
        assert!(encoded.get("settled_rollback_update").is_none());
    }
    let legacy = rolled_back(false, false);
    let legacy_json = serde_json::to_value(&legacy.lifecycle).unwrap();
    assert!(legacy_json["runtime_update"]["request"]
        .get("failed_at")
        .is_none());
    assert!(legacy_json.get("settled_rollback_update").is_none());

    // Invalid combinations rejected by SandboxRuntimeUpdateState::validate and SandboxLifecycleMetadata::validate.
    let cases: [(&str, fn(&mut Sandbox)); 6] = [
        ("invalid_rfc3339", |s| {
            s.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .failed_at = Some("not-a-timestamp".into());
        }),
        ("failed_without_started_at", |s| {
            s.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .started_at = None;
        }),
        ("failed_without_failure", |s| {
            s.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .failure = None;
        }),
        ("failed_with_completed_at", |s| {
            s.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .completed_at = Some(LATER.into());
        }),
        ("completed_with_failed_at_no_failure", |s| {
            let req = s
                .lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap();
            req.failure = None;
            req.completed_at = Some(LATER.into());
        }),
        ("failed_while_rotating", |s| {
            let mut rotating = native();
            admit(&mut rotating);
            let lease = rotating.in_flight_operation().unwrap().clone();
            rotating
                .park_failed_runtime_update(failure(), &lease, NOW.into())
                .unwrap();
            rotating
                .lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .failed_at = Some(LATER.into());
            *s = rotating;
        }),
    ];
    for (name, mutate) in cases {
        let mut sandbox = rolled_back(false, true);
        mutate(&mut sandbox);
        assert!(sandbox.validate().is_err(), "expected invalid: {name}");
    }
}

#[test]
fn in_progress_rollback_refuses_competing_work() {
    let mut sandbox = native();
    admit(&mut sandbox);
    let lease = sandbox.in_flight_operation().unwrap().clone();
    sandbox
        .park_failed_runtime_update(failure(), &lease, NOW.into())
        .unwrap();

    assert!(!sandbox.runtime_update_request_is_settled());
    assert!(sandbox.open_runtime_update_request().is_some());
    assert_eq!(
        sandbox.admitted_runtime_update_target(),
        Some(image('b').as_str())
    );
    assert!(sandbox.pause_eligibility().is_err());
    assert!(sandbox.revive_eligibility().is_err());

    let before = sandbox.clone();
    for target in [image('b'), image('c')] {
        assert!(sandbox
            .request_runtime_update(target, false, LATER.into())
            .is_err());
        assert_eq!(sandbox, before);
    }

    let same_target = SandboxImageRotationRequest {
        sandbox_id: sandbox.id.clone(),
        requested_at: LATER.into(),
        expected_runtime_version: image('b'),
    };
    assert_eq!(
        apply_image_rotation(&sandbox, &[], &same_target, |_| panic!("no lease")).unwrap(),
        SandboxMaintenanceApplication::Complete(SandboxMaintenanceOutcome::AlreadyScheduled)
    );
    let new_target = SandboxImageRotationRequest {
        expected_runtime_version: image('c'),
        ..same_target
    };
    assert_eq!(
        apply_image_rotation(&sandbox, &[], &new_target, |_| panic!("no lease")).unwrap(),
        SandboxMaintenanceApplication::Complete(SandboxMaintenanceOutcome::NotEligible)
    );
}

#[tokio::test]
async fn settled_rollback_preserves_cause_and_allows_pause_revive_and_fresh_update() {
    let latest = image('c');
    let stale = image('b');

    for (durable, paused) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut sandbox = rolled_back(paused, durable);
        let original = sandbox
            .retained_runtime_binding()
            .unwrap()
            .runtime_version
            .clone();

        // Failure cause and restored observed_version remain preserved.
        let state = sandbox.lifecycle.runtime_update.as_ref().unwrap();
        assert_eq!(state.observed_version, original);
        assert_eq!(state.request.as_ref().unwrap().failure, Some(failure()));
        assert!(sandbox.runtime_update_request_is_settled());
        assert!(sandbox.open_runtime_update_request().is_none());

        // Pause (when Active) and Revive (when Paused) remain admissible.
        if paused {
            let mut reviving = sandbox.clone();
            let revive_lease = successor(&reviving, MajorOpKind::ReviveSandbox);
            reviving.begin_revive(LATER.into(), revive_lease).unwrap();
            assert_eq!(reviving.status, SandboxStatus::Reviving);
        } else {
            let mut pausing = sandbox.clone();
            let pause_lease = successor(&pausing, MajorOpKind::PauseSandbox);
            pausing
                .begin_pause(LATER.into(), None, pause_lease)
                .unwrap();
            assert_eq!(pausing.status, SandboxStatus::Pausing);
        }

        // Fresh update service eligibility + stale target refusal + admission.
        sandbox.revision = 1;
        let store = Arc::new(InMemorySandboxStore::default());
        store.create_sandbox(sandbox.clone()).await.unwrap();
        let service = SandboxRuntimeUpdateService::new(store.clone(), latest.clone());
        assert!(service.can_update_to(&sandbox, &latest));
        assert!(service.retry_target(&sandbox, &latest).is_none());

        let owner = Caller {
            subject: sandbox.owner.clone(),
            authorization: Authorization::new([Capability::UseOwnSandboxes]),
        };
        assert!(matches!(
            service.request(&owner, &sandbox.id, &stale).await,
            Err(SandboxRuntimeUpdateError::TargetChanged)
        ));

        let queued = service.request(&owner, &sandbox.id, &latest).await.unwrap();
        assert!(!queued.lifecycle.settled_rollback_update);
        assert!(!queued.runtime_update_request_is_settled());
        let req = queued.open_runtime_update_request().unwrap();
        assert_eq!(req.target_version, latest);
        assert!(req.started_at.is_none());
        assert!(req.completed_at.is_none());
        assert!(req.failed_at.is_none());
        assert!(req.failure.is_none());

        let rotation = SandboxImageRotationRequest {
            sandbox_id: queued.id.clone(),
            requested_at: LATER.into(),
            expected_runtime_version: latest.clone(),
        };
        let expected_kind = if paused {
            MajorOpKind::ReviveSandbox
        } else {
            MajorOpKind::UpdateSandboxImage
        };
        let lease = successor(&queued, expected_kind);
        let SandboxMaintenanceApplication::Persist { sandbox: next, .. } =
            apply_image_rotation(&queued, &[], &rotation, |kind| {
                assert_eq!(kind, expected_kind);
                Ok(lease.clone())
            })
            .unwrap()
        else {
            panic!("fresh update after settled rollback was not admitted");
        };
        assert_eq!(next.in_flight_operation(), Some(&lease));
    }
}

#[test]
fn unverified_legacy_row_stays_blocked_and_verified_marker_fails_closed() {
    let latest = image('c');
    let store = Arc::new(InMemorySandboxStore::default());
    let service = SandboxRuntimeUpdateService::new(store, latest.clone());

    for paused in [false, true] {
        let mut unverified = rolled_back(paused, false);
        unverified.lifecycle.settled_rollback_update = false;
        assert!(!unverified.runtime_update_request_is_settled());
        assert!(unverified.open_runtime_update_request().is_some());
        assert!(!service.can_update_to(&unverified, &latest));
        assert!(unverified
            .request_runtime_update(latest.clone(), false, LATER.into())
            .is_err());
    }

    // Even if settled_rollback_update is true, in-flight Rotating must never be treated as settled.
    let mut rotating = native();
    admit(&mut rotating);
    let lease = rotating.in_flight_operation().unwrap().clone();
    rotating
        .park_failed_runtime_update(failure(), &lease, NOW.into())
        .unwrap();
    rotating.lifecycle.settled_rollback_update = true;
    assert!(!rotating.runtime_update_request_is_settled());
    assert!(rotating.open_runtime_update_request().is_some());

    // Direct begin_image_rotation refuses both durable failed_at and verified legacy rollback rows.
    for durable in [true, false] {
        let mut active = rolled_back(false, durable);
        let lease = successor(&active, MajorOpKind::UpdateSandboxImage);
        assert!(active
            .begin_image_rotation(image('b'), LATER.into(), lease)
            .is_err());
    }
}

#[test]
fn fail_followup_runtime_update_settles_unstarted_followup_request() {
    let mut sandbox = native();
    pause(&mut sandbox);
    let target = image('b');
    assert!(sandbox
        .request_runtime_update(target.clone(), false, NOW.into())
        .unwrap());
    let revive = successor(&sandbox, MajorOpKind::ReviveSandbox);
    sandbox
        .begin_revive_with_followup_update(target.clone(), NOW.into(), revive)
        .unwrap();

    // Non-matching target or no pending_followup_update is a no-op.
    let mut mismatched = sandbox.clone();
    mismatched
        .hydrate_pending_followup_update(Some(image('c')))
        .unwrap();
    mismatched.fail_followup_runtime_update(failure(), LATER.into());
    assert!(mismatched
        .runtime_update_request()
        .unwrap()
        .failed_at
        .is_none());

    // Matching unstarted followup request is marked terminal with started_at = requested_at.
    sandbox.fail_followup_runtime_update(failure(), LATER.into());
    sandbox.hydrate_pending_followup_update(None).unwrap();
    sandbox
        .transition(SandboxStatus::Paused, LATER.into(), None)
        .unwrap();
    sandbox.validate().unwrap();
    let req = sandbox.runtime_update_request().unwrap();
    assert_eq!(req.started_at.as_deref(), Some(NOW));
    assert_eq!(req.failed_at.as_deref(), Some(LATER));
    assert_eq!(req.failure, Some(failure()));
    assert!(req.completed_at.is_none());
    assert!(sandbox.runtime_update_request_is_settled());
    assert!(sandbox.open_runtime_update_request().is_none());

    // Fresh update can now be queued cleanly.
    assert!(sandbox
        .request_runtime_update(image('c'), false, LATER.into())
        .unwrap());
    assert_eq!(
        sandbox
            .open_runtime_update_request()
            .unwrap()
            .target_version,
        image('c')
    );

    // Calling fail_followup_runtime_update when already started/terminal is a no-op.
    let mut already_started = native();
    already_started.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: NOW.into(),
        observed_version: image('b'),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: image('b'),
            requested_at: NOW.into(),
            automatic: false,
            started_at: Some(NOW.into()),
            completed_at: None,
            failed_at: None,
            failure: None,
            retained_transition: None,
        }),
    });
    already_started
        .hydrate_pending_followup_update(Some(image('b')))
        .unwrap();
    let before = already_started.clone();
    already_started.fail_followup_runtime_update(failure(), LATER.into());
    assert_eq!(already_started, before);
}

#[test]
fn settled_rollback_lease_phase_preserved_until_next_operation() {
    let sandbox = rolled_back(false, true);
    let lease: &ActiveOpLease = sandbox.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(lease.phase, OpExecPhase::FencingRollback);
    assert!(sandbox.in_flight_operation().is_none());
}
