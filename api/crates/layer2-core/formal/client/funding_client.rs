use layer2_core::sandbox::model_credit::funding_phase::*;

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

pub fn advancing_funding_requires_the_exact_new_checkpoint() {
    let charged = PhaseState::Settled(Effect::Finished { spent: 63 });
    let wrong_charge = PhaseState::Settled(Effect::Finished { spent: 64 });
    let advanced = checkpoint_advanced(true, 9, 10, &charged, &charged);
    let duplicate = checkpoint_advanced(true, 9, 9, &charged, &charged);
    let wrong_reservation = checkpoint_advanced(false, 9, 10, &charged, &charged);
    let wrong_state = checkpoint_advanced(true, 9, 10, &charged, &PhaseState::InFlight);
    let mismatched_charge = checkpoint_advanced(true, 9, 10, &charged, &wrong_charge);
    assert(advanced && !duplicate && !wrong_reservation && !wrong_state && !mismatched_charge); // checks checkpoint_advance_rule with advancing_funding_requires_the_exact_new_checkpoint in command_funding::a_funding_transition_requires_the_exact_new_checkpoint
}

pub fn required_message_needs_configured_funding(required: bool, message: bool, configured: bool) {
    let result = funding_claim_route(required, message, configured);
    let unconfigured_message = funding_claim_route(true, true, false);
    let control = funding_claim_route(true, false, false);
    let funded = funding_claim_route(true, true, true);
    assert((result is RequireFundedMessage ==> required && message && configured) && unconfigured_message is FundingUnavailable && control is NoFundingNeeded && funded is RequireFundedMessage); // checks funding_claim_route_rule with required_message_needs_configured_funding in command_funding::funding_claim_and_dispatch_require_exact_authority
}

pub fn funded_dispatch_requires_the_same_fenced_operation(generation: Option<u64>, op: Option<(u64, bool)>) {
    let result = current_funded_dispatch(FundingDispatchTarget { runtime_generation: 3, operation_sequence: 7 }, generation, op);
    let same = current_funded_dispatch(FundingDispatchTarget { runtime_generation: 3, operation_sequence: 7 }, Some(3), Some((7, true)));
    let unfenced = current_funded_dispatch(FundingDispatchTarget { runtime_generation: 3, operation_sequence: 7 }, Some(3), Some((7, false)));
    let moved = current_funded_dispatch(FundingDispatchTarget { runtime_generation: 3, operation_sequence: 7 }, Some(4), Some((7, true)));
    assert((result ==> generation == Some(3) && op == Some((7, true))) && same && !unfenced && !moved); // checks funded_dispatch_binding_rule with funded_dispatch_requires_the_same_fenced_operation in command_funding::funding_claim_and_dispatch_require_exact_authority
}

} // verus!
