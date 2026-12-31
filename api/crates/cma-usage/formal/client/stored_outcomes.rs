use cma_usage::{
    budget::TurnReservation, conflict_plan, pending_terminal, v2_awaiting_booking,
    v2_conflict_budget, v2_enrolled, ConflictPlan, ConservativeBooking, DebitSource, StoredDebit,
};
use vstd::prelude::*;
use cma_usage::require_present_debit;

verus! {

fn check_present_debit() {
    let rejected = require_present_debit::<u64, u64>(Err(23));
    assert(rejected == Err(23)); // checks present_debit_rule as stored_present_debit with check_present_debit in budget_parent::stored_certification_keeps_terminal_states
    let decoded = require_present_debit::<u64, u64>(Ok(41));
    assert(decoded == Ok(Some(41)));
}

pub fn check_enrollment(reservation: &TurnReservation, booked: &TurnReservation)
    requires
        !reservation.settled, !reservation.final_usage_known, reservation.final_model_calls.is_none(),
        reservation.observed == 100, reservation.reserved_units == 100,
        booked.settled,
{
    let enrolled = v2_enrolled(reservation);
    assert(enrolled); // checks v2_enrollment_rule as stored_enrollment with check_enrollment in budget_parent::stored_certification_keeps_terminal_states
    let already_booked = v2_enrolled(booked);
    assert(!already_booked);
}

pub fn check_awaiting_booking(reservation: &TurnReservation)
    requires
        reservation.settled, !reservation.final_usage_known, reservation.final_model_calls.is_none(),
        reservation.reserved_units == 100, reservation.observed == 80,
{
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 86_400, owner_day: 1 };
    let plan = v2_awaiting_booking(reservation, debit);
    assert(plan.is_some()); // checks v2_awaiting_booking_rule as stored_waiting_booking with check_awaiting_booking in budget_parent::stored_certification_keeps_terminal_states
    let plan = plan.unwrap();
    assert(plan.expected_units == 100 && plan.observed_units == 80);
    assert(plan.debit.units == 100 && plan.debit.at == 86_400 && plan.debit.owner_day == 1);
    let certified = StoredDebit { source: DebitSource::Certified, ..debit };
    let rejected = v2_awaiting_booking(reservation, certified);
    assert(rejected.is_none());
}

pub fn check_conservative_coverage() {
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 0, owner_day: 0 };
    let booking = ConservativeBooking { debit, expected_units: 100, observed_units: 100 };
    let covers_exactly = booking.covers_observed();
    assert(covers_exactly); // checks conservative_booking_covers_rule as stored_conservative_coverage with check_conservative_coverage in budget_parent::stored_certification_keeps_terminal_states
    let more_observed = ConservativeBooking { debit, expected_units: 100, observed_units: 101 };
    let falls_short = more_observed.covers_observed();
    assert(!falls_short);
}

pub fn check_pending(reservation: &TurnReservation)
    requires
        !reservation.settled, !reservation.final_usage_known, reservation.final_model_calls.is_none(),
        reservation.observed == 30, reservation.reserved_units == 100,
{
    let exactly_observed = pending_terminal(reservation, 30);
    assert(exactly_observed); // checks stored_pending_rule as stored_pending_terminal with check_pending in budget_parent::stored_certification_keeps_terminal_states
    let exactly_reserved = pending_terminal(reservation, 100);
    assert(exactly_reserved);
    let below_observed = pending_terminal(reservation, 29);
    assert(!below_observed);
    let above_reserved = pending_terminal(reservation, 101);
    assert(!above_reserved);
}

pub fn check_v2_conflict_budget(reservation: &TurnReservation, insufficient: &TurnReservation)
    requires
        reservation.reserved_units == reservation.observed,
        insufficient.reserved_units < insufficient.observed,
{
    let exact = v2_conflict_budget(reservation);
    assert(exact); // checks v2_conflict_budget_rule as stored_conflict_v2_budget with check_v2_conflict_budget in budget_parent::stored_certification_keeps_terminal_states
    let below = v2_conflict_budget(insufficient);
    assert(!below);
}

pub fn check_conflict_plan(unbooked: &TurnReservation, booked: &TurnReservation)
    requires
        !unbooked.settled, !unbooked.final_usage_known, unbooked.final_model_calls.is_none(),
        unbooked.observed == 30, unbooked.reserved_units == 100,
        booked.settled, !booked.final_usage_known, booked.final_model_calls.is_none(),
        booked.observed == 30, booked.reserved_units == 100,
{
    let refused_no_debit = conflict_plan(booked, 29, None);
    assert(refused_no_debit is Refuse); // checks stored_conflict_rule as stored_conflict_plan with check_conflict_plan in budget_parent::stored_certification_keeps_terminal_states
    let before_settlement = conflict_plan(unbooked, 29, None);
    assert(before_settlement is AcceptUnbooked);
    let not_a_conflict = conflict_plan(unbooked, 30, None);
    assert(not_a_conflict is Refuse);
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 9, owner_day: 0 };
    let after_settlement = conflict_plan(booked, 29, Some(debit));
    assert(after_settlement matches ConflictPlan::CheckBooking(plan)
        && plan.expected_units == 100 && plan.observed_units == 30 && plan.debit.at == 9);
    let unexpected_debit = conflict_plan(unbooked, 29, Some(debit));
    assert(unexpected_debit is Refuse);
}

}
