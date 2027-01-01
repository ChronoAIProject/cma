use cma_core_store::outbox_debt_state::*;
use vstd::prelude::*;

verus! {

pub fn check_debt_counter_ceiling() {
    let exact = counters_exhausted(9_223_372_036_854_775_807, None);
    let below = counters_exhausted(0, Some(9_223_372_036_854_775_806));
    let revision = counters_exhausted(0, Some(9_223_372_036_854_775_807));
    let above = counters_exhausted(u64::MAX, None);
    assert(exact && !below && revision && !above); // checks debt_counter_ceiling with outbox_debt_state_client::check_debt_counter_ceiling in strand_c::debt_counters_and_settlement_phase
}

pub fn check_debt_settlement_phase(phase: DebtPhase) {
    let empty = permits_settlement(phase, false);
    let present = permits_settlement(phase, true);
    let settled = permits_settlement(DebtPhase::Settled, true);
    let pending = permits_settlement(DebtPhase::Pending, true);
    assert(empty && (present == (phase is Settled)) && settled && !pending); // checks debt_settlement_phase with outbox_debt_state_client::check_debt_settlement_phase in strand_c::debt_counters_and_settlement_phase
}

pub fn check_debt_resolution() {
    let absent = permits_resolution(DebtState {
        class: DebtClass::PoolClaimCleanup,
        phase: DebtPhase::Settled,
        resolution: None,
        sandbox_origin: true,
        has_source_guard: false,
        has_reservation: false,
        has_successor: false,
        has_settlement: false,
    });
    let recorded = permits_resolution(DebtState {
        class: DebtClass::PoolClaimCleanup,
        phase: DebtPhase::Settled,
        resolution: None,
        sandbox_origin: true,
        has_source_guard: false,
        has_reservation: false,
        has_successor: false,
        has_settlement: true,
    });
    assert(!absent && recorded); // checks debt_resolution_rule with outbox_debt_state_client::check_debt_resolution in strand_c::debt_phases_require_their_own_evidence
}

}
