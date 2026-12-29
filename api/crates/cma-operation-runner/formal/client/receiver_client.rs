use cma_operation_runner::receiver::{
    drain_outcome_to_publish, matches_revive_replacement, require_retryable, DrainCause,
    HandoffFailure, ReceiverIdentity, ReviveFrom,
};
use cma_sandbox_domain::{lease::OpExecPhase, ownership::OwnershipError};

verus! {

pub fn check_revive_replacement(kind: MajorOpKind, phase: OpExecPhase, generation: u64,
    source: ReviveFrom<'_>, identity: ReceiverIdentity<'_>) {
    proof { reveal_strlit("runtime"); reveal_strlit("home"); reveal_strlit("old"); reveal_strlit("new"); }
    let stale = matches_revive_replacement(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, 2,
        ReviveFrom::RetainedRuntime { runtime: "runtime", boot: "old", home: "home" },
        ReceiverIdentity { runtime: "runtime", boot: "old", home: "home" });
    assert(!stale); // checks revive_replacement_result with check_revive_replacement in receiver_cases::revive_requires_exact_home_and_runtime_with_a_fresh_boot
    let fresh = matches_revive_replacement(MajorOpKind::ReviveSandbox, OpExecPhase::Executing, 2,
        ReviveFrom::RetainedRuntime { runtime: "runtime", boot: "old", home: "home" },
        ReceiverIdentity { runtime: "runtime", boot: "new", home: "home" });
    assert(fresh);
    let ghost observed = identity;
    let outcome = matches_revive_replacement(kind, phase, generation, source, identity);
    let ghost replacement_has_identity = observed.runtime@.len() > 0 && observed.boot@.len() > 0 && observed.home@.len() > 0;
    let ghost can_use_source = match source {
        ReviveFrom::Allocation => true,
        ReviveFrom::RetainedRuntime { runtime, boot, home } =>
            observed.runtime@ == runtime@ && observed.home@ == home@ && observed.boot@ != boot@,
        ReviveFrom::AgentSlot => false,
    };
    assert(outcome == (kind is ReviveSandbox && phase is Executing && generation > 0
        && replacement_has_identity && can_use_source));
}

pub fn check_handoff_retry(failure: HandoffFailure, enabled: bool, detail: String)
    requires detail@ == "unavailable"@,
{
    let retained = require_retryable(HandoffFailure::ReceiverUnavailable(detail), false);
    assert(match retained { Ok(OwnershipError::Unavailable(message)) => message@ == "unavailable"@, _ => false }); // checks handoff_retry_result with check_handoff_retry in receiver_cases::retry_preserves_the_original_failure_payload
    let refused = require_retryable(HandoffFailure::Ownership(OwnershipError::Stale), true);
    assert(refused == Err(OwnershipError::Stale));
    let ghost supplied = failure;
    let result = require_retryable(failure, enabled);
    assert(match supplied {
        HandoffFailure::ReceiverUnavailable(message) => result == Ok(OwnershipError::Unavailable(message)),
        HandoffFailure::Ownership(error) if enabled && error is Unavailable => result == Ok(error),
        HandoffFailure::Ownership(error) => result == Err(error),
    });
}

pub fn check_drain_label(cause: DrainCause) {
    let prestop = DrainCause::PreStop.label();
    assert(prestop@ == "prestop"@); // checks drain_label_result with check_drain_label in receiver_cases::drain_labels_and_first_outcome_are_exact
    let shutdown = DrainCause::Shutdown.label();
    assert(shutdown@ == "shutdown"@);
    let label = cause.label();
    assert(label@ == match cause {
        DrainCause::PreStop => "prestop"@,
        DrainCause::Shutdown => "shutdown"@,
        DrainCause::OwnershipFailure => "ownership_failure"@,
        DrainCause::HttpFailure => "http_failure"@,
        DrainCause::StartupStalled => "startup_stalled"@,
    });
}

pub fn check_drain_publish(retained: &Option<u8>, proposed: u8) {
    let repeat = drain_outcome_to_publish(&Some(7u8), 11u8);
    assert(repeat is None); // checks drain_publish_result with check_drain_publish in receiver_cases::drain_labels_and_first_outcome_are_exact
    let first = drain_outcome_to_publish(&None, 7u8);
    assert(first == Some(7u8));
    let result = drain_outcome_to_publish(retained, proposed);
    assert(result == if retained is None { Some(proposed) } else { None });
}

}
