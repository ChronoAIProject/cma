use cma_core_store::operation_rules::restart_rollback_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_guard_fields() {
    let deadline = guard_fields(RollbackGuard::Deadline);
    assert(deadline.cutoff is Some); // checks rollback_guard_fields_rule with restart_rollback_rules_client::check_guard_fields in restart_rollback_rules::rollback_guard_preserves_inclusive_deadline
    assert(deadline.cutoff->Some_0.0@ == "$lte"@ && deadline.cutoff->Some_0.2 == 4_000);
    let live = guard_fields(RollbackGuard::Live);
    assert(live.cutoff is None && live.deadline_alternative is None);
}

pub fn check_reservation_update() {
    let initial = reservation_update(true, 10, Some(100));
    assert(initial matches ReservationUpdate::Write { until, .. } && until == 5_100); // checks rollback_reservation_update_rule with restart_rollback_rules_client::check_reservation_update in restart_rollback_rules::rollback_reservation_extends_only_initial_custody
    let resumed = reservation_update(false, 10, Some(100));
    assert(resumed matches ReservationUpdate::Write { until, extend, .. } && until == 10 && !extend);
    let pending = reservation_update(true, 10, None);
    assert(pending is ReadClock);
}

pub fn check_stopped_row() {
    let row = stopped_row(7, 13, "at");
    assert(row is Some && row->Some_0.authority == 13); // checks rollback_stopped_row_rule with restart_rollback_rules_client::check_stopped_row in restart_rollback_rules::rollback_stops_under_higher_authority
    assert(row->Some_0.revision == 8 && row->Some_0.clear_debt);
    assert(row->Some_0.status@ == "stopped"@ && row->Some_0.reason@ == "owner"@);
    assert(row->Some_0.unset@[0]@ == "control_restart_active_v1"@
        && row->Some_0.unset@[1]@ == "control_restart_dispatch_v1"@
        && row->Some_0.unset@[2]@ == "agent_restart_dispatch"@
        && row->Some_0.unset@[3]@ == "restart_rollback_reservation"@
        && row->Some_0.unset@[4]@ == "control_restart_stream_v1"@
        && row->Some_0.unset@[5]@ == "control_restart_relay_predecessor"@);
    let exhausted = stopped_row(u64::MAX, 13, "at");
    assert(exhausted is None);
}

pub fn check_rollback() {
    let missing = rollback_check(false, Some(Err(true)), None, None);
    assert(missing is Conflict); // checks rollback_check_rule with restart_rollback_rules_client::check_rollback in restart_rollback_rules::rollback_refuses_missing_reservation_before_corrupt_acceptance
    let corrupt = rollback_check(true, Some(Err(true)), None, None);
    assert(corrupt is Corrupt);
    let correct = rollback_check(true, Some(Ok(())), Some(true), Some(true));
    assert(correct is Confirmed);
}

pub fn check_rollback_read() {
    let lost = rollback_read("agent", 13, &1u8, &2u8, Some(false));
    assert(lost is Unconfirmed); // checks rollback_read_rule with restart_rollback_rules_client::check_rollback_read in restart_rollback_rules::rollback_readback_requires_both_witnesses
    let read = rollback_read("agent", 13, &1u8, &2u8, None);
    assert(read matches RollbackRead::Read { fence, finality, .. } && fence == 13 && finality == &2u8);
    let exact = rollback_read("agent", 13, &1u8, &2u8, Some(true));
    assert(exact is Applied);
}

pub fn check_reservation_read() {
    let missing = reservation_read("agent", 12, "op", &1u8, Some(Some(&1u8)), |a: &u8, b: &u8|
        -> (same: bool) ensures same == (*a == *b) { *a == *b }, None::<&u8>);
    assert(missing is DecodeLease); // checks rollback_reservation_read_rule with restart_rollback_rules_client::check_reservation_read in restart_rollback_rules::rollback_reservation_returns_the_stored_lease
    let held = reservation_read("agent", 12, "op", &1u8, Some(Some(&1u8)), |a: &u8, b: &u8|
        -> (same: bool) ensures same == (*a == *b) { *a == *b }, Some(&2u8));
    assert(held == ReservationRead::<u8, u8>::Applied(&2u8));
    let absent = reservation_read("agent", 12, "op", &1u8, Some(None), |a: &u8, b: &u8|
        -> (same: bool) ensures same == (*a == *b) { *a == *b }, Some(&2u8));
    assert(absent is Unconfirmed);
    let changed = reservation_read("agent", 12, "op", &1u8, Some(Some(&3u8)), |a: &u8, b: &u8|
        -> (same: bool) ensures same == (*a == *b) { *a == *b }, Some(&2u8));
    assert(changed is Unconfirmed);

    let unconstrained = |a: &u8, b: &u8| -> (same: bool)
        ensures same ==> *a == *b
    { *a == *b };
    let stored = &1u8;
    let expected = &1u8;
    assert(unconstrained.ensures((stored, expected), true));
    assert(unconstrained.ensures((stored, expected), false));
    assert(!rollback_reservation_comparison(expected, Some(Some(stored)), unconstrained));
}

pub fn check_rollback_evidence(expected: RollbackIdentity<'_>, observed: RollbackEvidence<'_>) {
    let accepted = rollback_evidence(expected, observed);
    assert(accepted ==> observed.authority > expected.writer && observed.live == 0); // checks rollback_evidence_rule with restart_rollback_rules_client::check_rollback_evidence in restart_rollback_rules::rollback_evidence_requires_higher_authority_and_no_processes
}

/// The same inputs have one answer.
proof fn reservation_read_has_one_answer<'a, T, L, F: FnOnce(&'a T, &'a T) -> bool>(
    agent: &'a str,
    fence: i64,
    operation: &'a str,
    reservation: &'a T,
    observed: Option<Option<&'a T>>,
    same: F,
    lease: Option<&'a L>,
    one: ReservationRead<'a, T, L>,
    other: ReservationRead<'a, T, L>,
)
    requires
        rollback_reservation_comparison(reservation, observed, same),
        rollback_reservation_read_rule(agent, fence, operation, reservation, observed, same, lease, one),
        rollback_reservation_read_rule(agent, fence, operation, reservation, observed, same, lease, other),
    ensures
        observed is Some ==> one == other,
        match (one, other) {
            (ReservationRead::Read { agent: a, fence: f, operation: o, phase: p, reservation: r },
             ReservationRead::Read { agent: b, fence: g, operation: q, phase: z, reservation: s }) =>
                a@ == b@ && f == g && o@ == q@ && p@ == z@ && r == s,
            _ => one == other,
        },
{
}

}
