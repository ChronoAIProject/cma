use cma_operation_runner::fenced_timeout::revive_replay_rules::{
    place_authorized_scope, placement_flag, replay_compared, replay_gate, replay_permit_equal,
    replay_scope_outcome, ReplayFailure, ReplayGate, ReplayScopeError,
};
use cma_operation_runner::fenced_timeout::PhaseBError;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::runtime::{RuntimeTransitionAction, RuntimeTransitionPermit};
use vstd::prelude::*;

verus! {

fn owned(text: &str) -> (owned: String)
    ensures
        owned@ == text@,
{
    let mut owned = String::new();
    owned.push_str(text);
    owned
}

fn permit(action: RuntimeTransitionAction, generation: u64) -> (built: RuntimeTransitionPermit<RuntimeHandle>)
    ensures
        built.runtime.0@ == "rt"@,
        built.generation == generation,
        built.controller_uid@ == "ctl"@,
        built.resource_version@ == "ver"@,
        built.operation_id@ == "op"@,
        built.action == action,
{
    proof {
        reveal_strlit("rt");
        reveal_strlit("ctl");
        reveal_strlit("ver");
        reveal_strlit("op");
    }
    RuntimeTransitionPermit {
        runtime: RuntimeHandle(owned("rt")),
        generation,
        controller_uid: owned("ctl"),
        resource_version: owned("ver"),
        operation_id: owned("op"),
        action,
    }
}

spec fn exact_permit(
    observed: &RuntimeTransitionPermit<RuntimeHandle>,
    expected: &RuntimeTransitionPermit<RuntimeHandle>,
) -> bool {
    &&& observed.runtime.0@ == expected.runtime.0@
    &&& observed.generation == expected.generation
    &&& observed.controller_uid@ == expected.controller_uid@
    &&& observed.resource_version@ == expected.resource_version@
    &&& observed.operation_id@ == expected.operation_id@
    &&& observed.action == expected.action
}

spec fn early_false(observed: ReplayGate) -> bool {
    observed matches ReplayGate::Early(Ok(flag)) && !flag
}

spec fn exact_error(
    observed: Result<bool, ReplayScopeError>, failure: ReplayFailure, message: &str,
) -> bool {
    observed matches Err(error) && error.failure == failure && error.text@ == message@
}

spec fn early_error(observed: ReplayGate, failure: ReplayFailure, message: &str) -> bool {
    observed matches ReplayGate::Early(outcome) && exact_error(outcome, failure, message)
}

pub fn replay_permit_equal_matches_every_field(action: RuntimeTransitionAction) {
    use cma_sandbox_contract::runtime::RuntimeTransitionAction::{Resume, Suspend};

    proof {
        reveal_strlit("other");
        reveal_strlit("");
    }
    let presented = permit(action, 7);
    let opposite = match action {
        Suspend => Resume,
        Resume => Suspend,
    };
    let mut runtime = permit(action, 7);
    runtime.runtime = RuntimeHandle(owned("other"));
    let mut controller = permit(action, 7);
    controller.controller_uid = owned("other");
    let mut version = permit(action, 7);
    version.resource_version = owned("other");
    let mut operation = permit(action, 7);
    operation.operation_id = owned("other");
    let same = replay_permit_equal(&presented, &permit(action, 7));
    let changed_runtime = replay_permit_equal(&presented, &runtime);
    let changed_generation = replay_permit_equal(&presented, &permit(action, 8));
    let changed_controller = replay_permit_equal(&presented, &controller);
    let changed_version = replay_permit_equal(&presented, &version);
    let changed_operation = replay_permit_equal(&presented, &operation);
    let changed_action = replay_permit_equal(&presented, &permit(opposite, 7));
    let mut blank_stored = permit(action, 7);
    blank_stored.controller_uid = owned("");
    let mut blank_presented = permit(action, 7);
    blank_presented.controller_uid = owned("");
    let same_blank = replay_permit_equal(&blank_stored, &blank_presented);
    assert(same && !changed_runtime && !changed_generation && !changed_controller && !changed_version && !changed_operation && !changed_action && same_blank); // checks replay_permit_equal_result with revive_replay_client::replay_permit_equal_matches_every_field in fenced_timeout::revive_replay_rules::replay_permit_equal_matches_every_field
}

pub fn compared_read_keeps_absence_and_the_error(action: RuntimeTransitionAction) {
    proof {
        reveal_strlit("");
    }
    let presented = permit(action, 7);
    let matched = replay_compared::<u8, u8>(Ok(Some(permit(action, 7))), &presented);
    let missed = replay_compared::<u8, u8>(Ok(Some(permit(action, 8))), &presented);
    let absent = replay_compared::<u8, u8>(Ok(None), &presented);
    let lost = replay_compared::<u8, u8>(Err(PhaseBError::CustodyLost), &presented);
    let mut marked_stored = permit(action, 7);
    marked_stored.operation_id = owned("");
    let mut marked_presented = permit(action, 7);
    marked_presented.operation_id = owned("");
    let marked = replay_compared::<u8, u8>(Ok(Some(marked_stored)), &marked_presented);
    assert((matched matches Ok(flag) && flag) && (missed matches Ok(flag) && !flag) && (absent matches Ok(flag) && !flag) && lost == Err(PhaseBError::CustodyLost) && (marked matches Ok(flag) && flag)); // checks stored_compared_relation with revive_replay_client::compared_read_keeps_absence_and_the_error in fenced_timeout::revive_replay_rules::compared_read_keeps_absence_and_the_error
}

pub fn scope_outcome_keeps_each_refusal() {
    let kept = replay_scope_outcome::<u8, u8>(Ok(replay_permit_equal(
        &permit(RuntimeTransitionAction::Suspend, 7),
        &permit(RuntimeTransitionAction::Suspend, 7),
    )));
    let dropped = replay_scope_outcome::<u8, u8>(Ok(replay_permit_equal(
        &permit(RuntimeTransitionAction::Suspend, 7),
        &permit(RuntimeTransitionAction::Suspend, 8),
    )));
    let lost = replay_scope_outcome::<u8, u8>(Err(PhaseBError::CustodyLost));
    let retry = replay_scope_outcome::<u8, u8>(Err(PhaseBError::RetryAfter(1)));
    let native_retry = replay_scope_outcome::<u8, u8>(Err(PhaseBError::RetryNativeHomeAt {
        ready_at: 2,
        class: None,
    }));
    let classed = replay_scope_outcome::<u8, u8>(Err(PhaseBError::RetryNativeHomeAt {
        ready_at: 3,
        class: Some("home"),
    }));
    let fatal = replay_scope_outcome::<u8, u8>(Err(PhaseBError::Fatal));
    let expired = replay_scope_outcome::<u8, u8>(Err(PhaseBError::CreateCredentialExpiry));
    let unverified = replay_scope_outcome::<u8, u8>(Err(PhaseBError::RetainedRuntimeUnverified));
    proof {
        reveal_strlit("retained provider scope temporarily unavailable");
        reveal_strlit("retained provider scope refused");
        reveal_strlit("the original runtime image could not be verified");
        reveal_strlit("home");
    }
    let unavailable = "retained provider scope temporarily unavailable";
    let refused = "retained provider scope refused";
    let runtime_unverified = "the original runtime image could not be verified";
    assert((kept matches Ok(flag) && flag) && (dropped matches Ok(flag) && !flag) && (lost matches Ok(flag) && !flag) && exact_error(retry, ReplayFailure::Unavailable, unavailable) && exact_error(native_retry, ReplayFailure::Unavailable, unavailable) && exact_error(classed, ReplayFailure::Unavailable, unavailable) && exact_error(fatal, ReplayFailure::Rejected, refused) && exact_error(expired, ReplayFailure::Rejected, refused) && exact_error(unverified, ReplayFailure::Rejected, runtime_unverified)); // checks replay_scope_outcome_relation with revive_replay_client::scope_outcome_keeps_each_refusal in fenced_timeout::revive_replay_rules::scope_outcome_keeps_each_refusal
}

pub fn placement_success_is_acceptance() {
    proof {
        reveal_strlit("home");
    }
    let accepted = placement_flag::<u8, u8>(Ok(()));
    let lost = placement_flag::<u8, u8>(Err(PhaseBError::CustodyLost));
    let retry = placement_flag::<u8, u8>(Err(PhaseBError::RetryAfter(1)));
    let classed = placement_flag::<u8, u8>(Err(PhaseBError::RetryNativeHomeAt {
        ready_at: 3,
        class: Some("home"),
    }));
    assert((accepted matches Ok(flag) && flag) && lost == Err(PhaseBError::CustodyLost) && retry == Err(PhaseBError::RetryAfter(1)) && classed == Err(PhaseBError::RetryNativeHomeAt { ready_at: 3, class: Some("home") })); // checks placement_flag_relation with revive_replay_client::placement_success_is_acceptance in fenced_timeout::revive_replay_rules::placement_success_is_acceptance
}

pub fn replay_gate_returns_before_placement(action: RuntimeTransitionAction) {
    use cma_sandbox_contract::runtime::RuntimeTransitionAction::{Resume, Suspend};

    proof {
        reveal_strlit("rt");
        reveal_strlit("ctl");
        reveal_strlit("ver");
        reveal_strlit("op");
        reveal_strlit("other");
    }
    let presented = permit(action, 7);
    let opposite = match action {
        Suspend => Resume,
        Resume => Suspend,
    };
    let mut runtime = permit(action, 7);
    runtime.runtime = RuntimeHandle(owned("other"));
    let mut controller = permit(action, 7);
    controller.controller_uid = owned("other");
    let mut version = permit(action, 7);
    version.resource_version = owned("other");
    let mut operation = permit(action, 7);
    operation.operation_id = owned("other");

    let changed_runtime = replay_gate::<u8, u8>(&presented, Ok(Some(runtime)));
    let changed_generation = replay_gate::<u8, u8>(&presented, Ok(Some(permit(action, 8))));
    let changed_controller = replay_gate::<u8, u8>(&presented, Ok(Some(controller)));
    let changed_version = replay_gate::<u8, u8>(&presented, Ok(Some(version)));
    let changed_operation = replay_gate::<u8, u8>(&presented, Ok(Some(operation)));
    let changed_action = replay_gate::<u8, u8>(&presented, Ok(Some(permit(opposite, 7))));
    let missing = replay_gate::<u8, u8>(&presented, Ok(None));
    let lost = replay_gate::<u8, u8>(&presented, Err(PhaseBError::CustodyLost));
    let retry = replay_gate::<u8, u8>(&presented, Err(PhaseBError::RetryAfter(1)));
    let native_retry = replay_gate::<u8, u8>(
        &presented, Err(PhaseBError::RetryNativeHomeAt { ready_at: 2, class: None }),
    );
    let fatal = replay_gate::<u8, u8>(&presented, Err(PhaseBError::Fatal));
    let expired = replay_gate::<u8, u8>(&presented, Err(PhaseBError::CreateCredentialExpiry));
    let unverified = replay_gate::<u8, u8>(&presented, Err(PhaseBError::RetainedRuntimeUnverified));
    let authorized = replay_gate::<u8, u8>(&presented, Ok(Some(permit(action, 7))));

    let unavailable = "retained provider scope temporarily unavailable";
    let refused = "retained provider scope refused";
    let runtime_unverified = "the original runtime image could not be verified";
    assert((authorized matches ReplayGate::Authorized(scope) && exact_permit(&scope, &presented)) && early_false(changed_runtime) && early_false(changed_generation) && early_false(changed_controller) && early_false(changed_version) && early_false(changed_operation) && early_false(changed_action) && early_false(missing) && early_false(lost) && early_error(retry, ReplayFailure::Unavailable, unavailable) && early_error(native_retry, ReplayFailure::Unavailable, unavailable) && early_error(fatal, ReplayFailure::Rejected, refused) && early_error(expired, ReplayFailure::Rejected, refused) && early_error(unverified, ReplayFailure::Rejected, runtime_unverified)); // checks replay_gate_result with revive_replay_client::replay_gate_returns_before_placement in fenced_timeout::revive_replay_rules::replay_gate_returns_before_placement
}

pub fn place_authorized_scope_keeps_the_authorized_permit(action: RuntimeTransitionAction) {
    let expected = permit(action, 7);
    let placed = place_authorized_scope::<u8, u8>(permit(action, 7), Ok(()));
    let lost = place_authorized_scope::<u8, u8>(permit(action, 7), Err(PhaseBError::CustodyLost));
    let retry = place_authorized_scope::<u8, u8>(permit(action, 7), Err(PhaseBError::RetryAfter(1)));
    let native_retry = place_authorized_scope::<u8, u8>(
        permit(action, 7), Err(PhaseBError::RetryNativeHomeAt { ready_at: 2, class: None }),
    );
    let fatal = place_authorized_scope::<u8, u8>(permit(action, 7), Err(PhaseBError::Fatal));
    let expired = place_authorized_scope::<u8, u8>(
        permit(action, 7), Err(PhaseBError::CreateCredentialExpiry),
    );
    let unverified = place_authorized_scope::<u8, u8>(
        permit(action, 7), Err(PhaseBError::RetainedRuntimeUnverified),
    );

    let unavailable = "retained provider scope temporarily unavailable";
    let refused = "retained provider scope refused";
    let runtime_unverified = "the original runtime image could not be verified";
    let ghost exact = exact_permit(&placed.scope, &expected) && placed.outcome == Ok(true)
        && exact_permit(&lost.scope, &expected) && lost.outcome == Ok(false)
        && exact_permit(&retry.scope, &expected)
        && exact_error(retry.outcome, ReplayFailure::Unavailable, unavailable)
        && exact_permit(&native_retry.scope, &expected)
        && exact_error(native_retry.outcome, ReplayFailure::Unavailable, unavailable)
        && exact_permit(&fatal.scope, &expected)
        && exact_error(fatal.outcome, ReplayFailure::Rejected, refused)
        && exact_permit(&expired.scope, &expected)
        && exact_error(expired.outcome, ReplayFailure::Rejected, refused)
        && exact_permit(&unverified.scope, &expected)
        && exact_error(unverified.outcome, ReplayFailure::Rejected, runtime_unverified);
    assert(exact); // checks place_authorized_scope_result with revive_replay_client::place_authorized_scope_keeps_the_authorized_permit in fenced_timeout::revive_replay_rules::place_authorized_scope_keeps_the_authorized_permit
}

}
