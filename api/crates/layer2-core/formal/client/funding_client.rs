use layer2_core::sandbox::model_credit::funding_phase::*;
use vstd::prelude::*;

verus! {

pub fn mismatch_precedes_dispatch_phase() {
    let result = dispatch_readback(true, false, &PhaseState::InFlight);
    assert(result is CheckpointChanged); // checks dispatch_readback_rule
}

pub fn inflight_failure_never_releases() {
    let result = failed_dispatch_plan(true, &PhaseState::InFlight, 63);
    assert(result is ReconciliationRequired); // checks failed_dispatch_plan_rule
}

pub fn terminal_reconciliation_needs_the_exact_hold() {
    let stale = funding_reconciliation(false, true, &PhaseState::Reserved);
    let live = funding_reconciliation(true, false, &PhaseState::Reserved);
    let terminal = funding_reconciliation(true, true, &PhaseState::Reserved);
    assert(stale is CheckpointChanged && live is Retain && terminal is SettleReservedAsNotStarted); // checks funding_reconciliation_rule
}

} // verus!
