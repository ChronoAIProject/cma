use cma_usage::{applied_booking, applied_booking_holds, budget::TurnReservation, AppliedBooking, DebitSource, StoredDebit};
use vstd::prelude::*;

verus! {

pub fn check_applied_booking(reservation: &TurnReservation)
    requires
        reservation.settled, reservation.final_usage_known, reservation.final_model_calls == Some(2),
        reservation.observed == 30, reservation.reserved_units == 100,
{
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 86_400, owner_day: 1 };
    let booked = applied_booking(reservation, 30, 2, debit, -70);
    assert(booked.is_some()); // checks applied_booking_rule as stored_applied_booking with check_applied_booking in store::budget::certification::tests::stored_certification_keeps_terminal_states
    let booked = booked.unwrap();
    assert(booked.expected_units == 100 && booked.debit.units == 100);
    assert(booked.final_units == 30 && booked.correction == -70);
    assert(booked.debit.at == 86_400 && booked.debit.owner_day == 1);

    let wrong_calls = applied_booking(reservation, 30, 1, debit, -70);
    assert(wrong_calls.is_none());
    let certified = StoredDebit { source: DebitSource::Certified, ..debit };
    let certified = applied_booking(reservation, 30, 2, certified, 0).unwrap();
    assert(certified.expected_units == 30);
}

pub fn check_applied_correction() {
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 0, owner_day: 0 };
    let plan = AppliedBooking { debit, expected_units: 100, final_units: 30, correction: -70 };
    let correct = plan.matches_correction();
    assert(correct); // checks applied_correction_rule as stored_applied_correction with check_applied_correction in store::budget::certification::tests::stored_certification_keeps_terminal_states
    let wrong = AppliedBooking { correction: 70, ..plan };
    let opposite_sign = wrong.matches_correction();
    assert(!opposite_sign);
}

pub fn check_applied_booking_holds(reservation: &TurnReservation)
    requires
        reservation.settled, reservation.final_usage_known, reservation.final_model_calls == Some(2),
        reservation.observed == 30, reservation.reserved_units == 100,
{
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 86_400, owner_day: 1 };
    let all = applied_booking_holds(reservation, 30, 2, debit, -70, |debit: StoredDebit, units: u64| -> (r: bool) ensures r { true });
    let day = applied_booking_holds(reservation, 30, 2, debit, -70, |debit: StoredDebit, units: u64| -> (r: bool) ensures !r { false });
    let sign = applied_booking_holds(reservation, 30, 2, debit, 70, |debit: StoredDebit, units: u64| -> (r: bool) ensures r { true });
    let calls = applied_booking_holds(reservation, 30, 1, debit, -70, |debit: StoredDebit, units: u64| -> (r: bool) ensures r { true });
    assert(all && !day && !sign && !calls); // checks applied_booking_holds_rule as stored_applied_holds with stored_applied::check_applied_booking_holds in stored_certification::an_applied_correction_needs_its_plan_its_day_and_its_difference
}

pub fn check_applied_booking_answers(reservation: &TurnReservation)
    requires !reservation.settled,
{
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 86_400, owner_day: 1 };
    let vague = |debit: StoredDebit, units: u64| -> (r: bool) ensures r || !r { true };
    let unread = applied_booking_holds(reservation, 30, 2, debit, -70, vague);
    assert(!unread);
}

/// The same correction has one answer.
proof fn an_applied_booking_has_one_answer<B: FnOnce(StoredDebit, u64) -> bool>(
    reservation: &TurnReservation, final_units: u64, receipt_calls: u64, debit: StoredDebit, correction: i64, booked: B, one: bool, other: bool,
)
    requires
        cma_usage::applied_booking_answers(reservation, final_units, receipt_calls, debit, correction, booked),
        cma_usage::applied_booking_holds_rule(reservation, final_units, receipt_calls, debit, correction, booked, one),
        cma_usage::applied_booking_holds_rule(reservation, final_units, receipt_calls, debit, correction, booked, other),
    ensures
        one == other,
{
}

}
