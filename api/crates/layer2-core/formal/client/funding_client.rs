use layer2_core::sandbox::model_credit::funding_phase::*;
use vstd::prelude::*;

verus! {

pub fn mismatch_precedes_dispatch_phase() {
    let result = dispatch_readback(true, false, &PhaseState::InFlight);
    assert(result is CheckpointChanged); // checks dispatch_readback_rule with mismatch_precedes_dispatch_phase in command_funding::exact_identity_wins_before_dispatch_phase
}

pub fn inflight_failure_never_releases() {
    let result = failed_dispatch_plan(true, &PhaseState::InFlight, 63);
    assert(result is ReconciliationRequired); // checks failed_dispatch_plan_rule with inflight_failure_never_releases in command_funding::a_failed_dispatch_releases_only_the_exact_reserved_hold
}

pub fn terminal_reconciliation_needs_the_exact_hold() {
    let stale = funding_reconciliation(false, true, &PhaseState::Reserved);
    let live = funding_reconciliation(true, false, &PhaseState::Reserved);
    let terminal = funding_reconciliation(true, true, &PhaseState::Reserved);
    assert(stale is CheckpointChanged && live is Retain && terminal is SettleReservedAsNotStarted); // checks funding_reconciliation_rule with terminal_reconciliation_needs_the_exact_hold in command_funding::reconciling_a_terminal_command_releases_only_an_unstarted_hold
}

} // verus!
