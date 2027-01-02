use cma_operation_runner::fenced_timeout::revive_replay_rules::{
    place_authorized_scope, placement_flag, replay_compared, replay_gate, replay_permit_equal,
    replay_scope_outcome, ReplayFailure, ReplayGate, ReplayScopeError,
};
use cma_operation_runner::fenced_timeout::PhaseBError;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::runtime::RuntimeTransitionAction::{Resume, Suspend};
use cma_sandbox_contract::runtime::{RuntimeTransitionAction, RuntimeTransitionPermit};

fn permit(
    action: RuntimeTransitionAction,
    runtime: &str,
    generation: u64,
    controller: &str,
    version: &str,
    operation: &str,
) -> RuntimeTransitionPermit<RuntimeHandle> {
    RuntimeTransitionPermit {
        runtime: RuntimeHandle::new(runtime),
        generation,
        controller_uid: controller.to_owned(),
        resource_version: version.to_owned(),
        operation_id: operation.to_owned(),
        action,
    }
}

fn base(action: RuntimeTransitionAction) -> RuntimeTransitionPermit<RuntimeHandle> {
    permit(action, "runtime", 7, "controller", "version", "operation")
}

fn early_outcome(
    gate: ReplayGate,
) -> Result<bool, cma_operation_runner::fenced_timeout::revive_replay_rules::ReplayScopeError> {
    match gate {
        ReplayGate::Early(outcome) => outcome,
        ReplayGate::Authorized(_) => panic!("placement was reached"),
    }
}

fn place(
    presented: &RuntimeTransitionPermit<RuntimeHandle>,
    placement: Result<(), PhaseBError<u8, u8>>,
) -> Result<bool, cma_operation_runner::fenced_timeout::revive_replay_rules::ReplayScopeError> {
    match replay_gate::<u8, u8>(presented, Ok(Some(presented.clone()))) {
        ReplayGate::Authorized(scope) => place_authorized_scope(scope, placement).outcome,
        ReplayGate::Early(outcome) => outcome,
    }
}

#[test]
fn replay_gate_returns_before_placement() {
    let suspend = base(Suspend);
    let resume = base(Resume);
    assert!(matches!(place(&suspend, Ok(())), Ok(true)));
    assert!(matches!(place(&resume, Ok(())), Ok(true)));

    let mut runtime = suspend.clone();
    runtime.runtime = RuntimeHandle::new("other");
    let mut generation = suspend.clone();
    generation.generation = 8;
    let mut controller = suspend.clone();
    controller.controller_uid = "other".to_owned();
    let mut version = suspend.clone();
    version.resource_version = "other".to_owned();
    let mut operation = suspend.clone();
    operation.operation_id = "other".to_owned();
    for changed in [
        runtime,
        generation,
        controller,
        version,
        operation,
        resume.clone(),
    ] {
        assert_eq!(
            early_outcome(replay_gate::<u8, u8>(&suspend, Ok(Some(changed)))),
            Ok(false)
        );
    }

    assert_eq!(
        early_outcome(replay_gate::<u8, u8>(&suspend, Ok(None))),
        Ok(false)
    );
    assert_eq!(
        early_outcome(replay_gate::<u8, u8>(
            &suspend,
            Err(PhaseBError::CustodyLost)
        )),
        Ok(false)
    );
    let retry = early_outcome(replay_gate::<u8, u8>(
        &suspend,
        Err(PhaseBError::RetryAfter(1)),
    ));
    assert!(
        matches!(retry, Err(error) if error.failure == ReplayFailure::Unavailable && error.text == "retained provider scope temporarily unavailable")
    );
    assert_eq!(
        early_outcome(replay_gate::<u8, u8>(
            &resume,
            Err(PhaseBError::RetryNativeHomeAt {
                ready_at: 4,
                class: Some("home"),
            }),
        )),
        retry
    );
    let fatal = early_outcome(replay_gate::<u8, u8>(&suspend, Err(PhaseBError::Fatal)));
    let expiry = early_outcome(replay_gate::<u8, u8>(
        &resume,
        Err(PhaseBError::CreateCredentialExpiry),
    ));
    assert!(
        matches!(fatal, Err(error) if error.failure == ReplayFailure::Rejected && error.text == "retained provider scope refused")
    );
    assert_eq!(fatal, expiry);
    assert!(matches!(
        early_outcome(replay_gate::<u8, u8>(
            &suspend,
            Err(PhaseBError::RetainedRuntimeUnverified),
        )),
        Err(error) if error.text == "the original runtime image could not be verified"
    ));

    assert_eq!(place(&suspend, Err(PhaseBError::CustodyLost)), Ok(false));
    let placed_retry = place(&suspend, Err(PhaseBError::RetryAfter(2)));
    let placed_native = place(
        &suspend,
        Err(PhaseBError::RetryNativeHomeAt {
            ready_at: 3,
            class: None,
        }),
    );
    assert_eq!(placed_retry, placed_native);
    assert!(matches!(
        placed_retry,
        Err(error) if error.failure == ReplayFailure::Unavailable
    ));
    let placed_fatal = place(&suspend, Err(PhaseBError::Fatal));
    let placed_expiry = place(&suspend, Err(PhaseBError::CreateCredentialExpiry));
    assert_eq!(placed_fatal, placed_expiry);
    assert!(matches!(
        placed_fatal,
        Err(error) if error.text == "retained provider scope refused"
    ));
    assert!(matches!(
        place(&suspend, Err(PhaseBError::RetainedRuntimeUnverified)),
        Err(error) if error.text == "the original runtime image could not be verified"
    ));
}

#[test]
fn place_authorized_scope_keeps_the_authorized_permit() {
    let suspend = base(Suspend);
    let placed = place_authorized_scope::<u8, u8>(suspend.clone(), Ok(()));
    assert_eq!(placed.scope, suspend);
    assert_eq!(placed.outcome, Ok(true));

    let lost = place_authorized_scope::<u8, u8>(suspend.clone(), Err(PhaseBError::CustodyLost));
    assert_eq!(lost.scope, suspend);
    assert_eq!(lost.outcome, Ok(false));

    let retry = place_authorized_scope::<u8, u8>(suspend.clone(), Err(PhaseBError::RetryAfter(2)));
    let native = place_authorized_scope::<u8, u8>(
        suspend.clone(),
        Err(PhaseBError::RetryNativeHomeAt {
            ready_at: 3,
            class: None,
        }),
    );
    assert_eq!(retry.scope, suspend);
    assert_eq!(retry.outcome, native.outcome);
    assert!(matches!(
        retry.outcome,
        Err(error) if error.failure == ReplayFailure::Unavailable && error.text == "retained provider scope temporarily unavailable"
    ));

    let fatal = place_authorized_scope::<u8, u8>(suspend.clone(), Err(PhaseBError::Fatal));
    let expiry =
        place_authorized_scope::<u8, u8>(suspend.clone(), Err(PhaseBError::CreateCredentialExpiry));
    assert_eq!(fatal.scope, suspend);
    assert_eq!(fatal.outcome, expiry.outcome);
    assert!(matches!(
        fatal.outcome,
        Err(error) if error.failure == ReplayFailure::Rejected && error.text == "retained provider scope refused"
    ));

    let unverified = place_authorized_scope::<u8, u8>(
        suspend.clone(),
        Err(PhaseBError::RetainedRuntimeUnverified),
    );
    assert_eq!(unverified.scope, suspend);
    assert!(matches!(
        unverified.outcome,
        Err(error) if error.text == "the original runtime image could not be verified"
    ));
}

#[test]
fn replay_permit_equal_matches_every_field() {
    for action in [Suspend, Resume] {
        let presented = base(action);
        let opposite = if action == Suspend { Resume } else { Suspend };
        assert!(replay_permit_equal(&presented, &base(action)));
        let mut runtime = presented.clone();
        runtime.runtime = RuntimeHandle::new("other");
        let mut generation = presented.clone();
        generation.generation = 8;
        let mut controller = presented.clone();
        controller.controller_uid = "other".to_owned();
        let mut version = presented.clone();
        version.resource_version = "other".to_owned();
        let mut operation = presented.clone();
        operation.operation_id = "other".to_owned();
        let mut changed_action = presented.clone();
        changed_action.action = opposite;
        for changed in [
            runtime,
            generation,
            controller,
            version,
            operation,
            changed_action,
        ] {
            assert!(!replay_permit_equal(&presented, &changed));
        }
        let mut blank_stored = presented.clone();
        blank_stored.controller_uid.clear();
        let mut blank_presented = presented.clone();
        blank_presented.controller_uid.clear();
        assert!(replay_permit_equal(&blank_stored, &blank_presented));
        blank_presented.generation = 8;
        assert!(!replay_permit_equal(&blank_stored, &blank_presented));
    }
}

#[test]
fn compared_read_keeps_absence_and_the_error() {
    let presented = base(Suspend);
    assert_eq!(
        replay_compared::<u8, u8>(Ok(Some(presented.clone())), &presented),
        Ok(true)
    );
    assert_eq!(
        replay_compared::<u8, u8>(Ok(Some(base(Resume))), &presented),
        Ok(false)
    );
    assert_eq!(replay_compared::<u8, u8>(Ok(None), &presented), Ok(false));
    let mut marked_stored = presented.clone();
    marked_stored.operation_id.clear();
    let mut marked_presented = presented.clone();
    marked_presented.operation_id.clear();
    assert_eq!(
        replay_compared::<u8, u8>(Ok(Some(marked_stored)), &marked_presented),
        Ok(true)
    );
    assert_eq!(
        replay_compared::<u8, u8>(Err(PhaseBError::CustodyLost), &presented),
        Err(PhaseBError::CustodyLost)
    );
}

#[test]
fn scope_outcome_keeps_each_refusal() {
    assert_eq!(replay_scope_outcome::<u8, u8>(Ok(true)), Ok(true));
    assert_eq!(replay_scope_outcome::<u8, u8>(Ok(false)), Ok(false));
    assert_eq!(
        replay_scope_outcome::<u8, u8>(Err(PhaseBError::CustodyLost)),
        Ok(false)
    );
    let unavailable = Err(ReplayScopeError {
        failure: ReplayFailure::Unavailable,
        text: "retained provider scope temporarily unavailable",
    });
    assert_eq!(
        replay_scope_outcome::<u8, u8>(Err(PhaseBError::RetryAfter(1))),
        unavailable
    );
    assert_eq!(
        replay_scope_outcome::<u8, u8>(Err(PhaseBError::RetryNativeHomeAt {
            ready_at: 4,
            class: Some("home"),
        })),
        unavailable
    );
    let refused = Err(ReplayScopeError {
        failure: ReplayFailure::Rejected,
        text: "retained provider scope refused",
    });
    assert_eq!(
        replay_scope_outcome::<u8, u8>(Err(PhaseBError::Fatal)),
        refused
    );
    assert_eq!(
        replay_scope_outcome::<u8, u8>(Err(PhaseBError::CreateCredentialExpiry)),
        refused
    );
    assert_eq!(
        replay_scope_outcome::<u8, u8>(Err(PhaseBError::RetainedRuntimeUnverified)),
        Err(ReplayScopeError {
            failure: ReplayFailure::Rejected,
            text: "the original runtime image could not be verified",
        })
    );
}

#[test]
fn placement_success_is_acceptance() {
    assert_eq!(placement_flag::<u8, u8>(Ok(())), Ok(true));
    assert_eq!(
        placement_flag::<u8, u8>(Err(PhaseBError::CustodyLost)),
        Err(PhaseBError::CustodyLost)
    );
    assert_eq!(
        placement_flag::<u8, u8>(Err(PhaseBError::RetryAfter(1))),
        Err(PhaseBError::RetryAfter(1))
    );
    assert_eq!(
        placement_flag::<u8, u8>(Err(PhaseBError::RetryNativeHomeAt {
            ready_at: 3,
            class: Some("home"),
        })),
        Err(PhaseBError::RetryNativeHomeAt {
            ready_at: 3,
            class: Some("home"),
        })
    );
}
