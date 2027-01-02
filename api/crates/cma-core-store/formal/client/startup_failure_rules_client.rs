use cma_core_store::operation_rules::startup_failure_rules::*;
use vstd::prelude::*;

verus! {

pub fn terminal_proof() {
    let replay = startup_terminal_proof_write(TerminalProofSource::RetainedCheckout(29u64), None, Some(true));
    let competing = startup_terminal_proof_write(TerminalProofSource::RetainedCheckout(29u64), Some(false), Some(true));
    assert(replay == TerminalProofWrite::GuardRetainedCheckout(29u64) && competing is Refuse); // checks startup_terminal_proof_rule with startup_failure_rules_client::terminal_proof in startup_failure_rules::startup_failure_proof_follows_the_actual_rollback_source
    let purged = startup_terminal_proof_write(TerminalProofSource::<u64>::Purged, Some(true), None);
    let dirty = startup_terminal_proof_write(TerminalProofSource::CheckoutObservedOnPurge(23u64), Some(true), None);
    assert(purged is GuardPurge && dirty == TerminalProofWrite::GuardPurgeAndKeepCheckout(23u64));
}

pub fn failure_order() {
    let row = 10u16;
    let bound = 20u16;
    let agent = 30u16;
    let projection = 40u16;
    let event = 38u64;
    let complete = StartupFailure {
        scope_current: true, fence: Some(FailureAuthority::Current), row: Some(Some(&row)),
        proof: Some(Some(&bound)), agent: Some(Some(&agent)), parents_pinned: Some(true),
        command_checked: true, projection: Some(&projection), guarded: Some(FailureAuthority::Current),
        agent_written: true, worktree_written: true, event: Some(&event),
        command_settled: true, ended: None,
    };
    let guard = startup_failure_step(&StartupFailure { guarded: None, ..complete });
    let released = startup_failure_step(&complete);
    assert(guard == StartupFailureStep::GuardWrite(&projection) && released == StartupFailureStep::EndLease(&projection, &event)); // checks startup_failure_apply_rule with startup_failure_rules_client::failure_order in startup_failure_rules::startup_failure_keeps_the_fence_and_event_order
    let bind = startup_failure_step(&StartupFailure { proof: None, ..complete });
    let agent_read = startup_failure_step(&StartupFailure { agent: None, ..complete });
    let prepare = startup_failure_step(&StartupFailure { projection: None, ..complete });
    assert(bind == StartupFailureStep::BindProof(&row));
    assert(agent_read == StartupFailureStep::CheckAgent(&bound));
    assert(prepare == StartupFailureStep::BuildProjection(&agent));
    let foreign = startup_failure_step(&StartupFailure { proof: Some(None), ..complete });
    assert(foreign == StartupFailureStep::Answer(FailureAuthority::Superseded));
    let moved = startup_failure_step(&StartupFailure {
        fence: Some(FailureAuthority::StaleFence), ..complete
    });
    assert(moved == StartupFailureStep::Answer(FailureAuthority::StaleFence));
    let no_event = startup_failure_step(&StartupFailure { event: None, ..complete });
    assert(no_event is AppendEvent);
}

}
