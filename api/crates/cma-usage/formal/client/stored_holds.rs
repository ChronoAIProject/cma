use cma_usage::{
    budget::TurnReservation, conflict_holds, conservative_booking_holds, v2_conflict_holds,
    ConservativeBooking, DebitSource, StoredDebit,
};
use vstd::prelude::*;

verus! {

pub fn check_conservative_booking_holds() {
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 0, owner_day: 0 };
    let covered = ConservativeBooking { debit, expected_units: 100, observed_units: 100 };
    let short = ConservativeBooking { debit, expected_units: 100, observed_units: 101 };
    let both = conservative_booking_holds(&covered, |debit: StoredDebit, units: u64| -> (r: bool) ensures r { true });
    let day = conservative_booking_holds(&covered, |debit: StoredDebit, units: u64| -> (r: bool) ensures !r { false });
    let amount = conservative_booking_holds(&short, |debit: StoredDebit, units: u64| -> (r: bool) ensures r { true });
    assert(both && !day && !amount); // checks conservative_booking_holds_rule as stored_conservative_holds with stored_holds::check_conservative_booking_holds in stored_certification::a_conservative_booking_needs_its_day_and_its_coverage
}

pub fn check_conflict_holds(unbooked: &TurnReservation, booked: &TurnReservation)
    requires
        !unbooked.settled, !unbooked.final_usage_known, unbooked.final_model_calls is None,
        unbooked.observed == 30, unbooked.reserved_units == 100,
        booked.settled, !booked.final_usage_known, booked.final_model_calls is None,
        booked.observed == 30, booked.reserved_units == 100,
{
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 0, owner_day: 0 };
    let before = conflict_holds(unbooked, 29, None, |debit: StoredDebit, units: u64| -> (r: bool) ensures !r { false });
    let after = conflict_holds(booked, 29, Some(debit), |debit: StoredDebit, units: u64| -> (r: bool) ensures r { true });
    let day = conflict_holds(booked, 29, Some(debit), |debit: StoredDebit, units: u64| -> (r: bool) ensures !r { false });
    let missing = conflict_holds(booked, 29, None, |debit: StoredDebit, units: u64| -> (r: bool) ensures r { true });
    assert(before && after && !day && !missing); // checks stored_conflict_holds_rule as stored_conflict_holds with stored_holds::check_conflict_holds in stored_certification::a_conflict_holds_unbooked_before_settlement_and_booked_after_it
}

pub fn check_v2_conflict_holds(booked: &TurnReservation, over: &TurnReservation)
    requires
        booked.settled, !booked.final_usage_known, booked.final_model_calls is None,
        booked.observed == 30, booked.reserved_units == 100,
        over.observed == 101, over.reserved_units == 100,
{
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 0, owner_day: 0 };
    let all = v2_conflict_holds(booked, || -> (r: Option<u64>) ensures r == Some(29u64) { Some(29) }, Some(debit), |debit: StoredDebit, units: u64| -> (r: bool) ensures r { true });
    let receipt = v2_conflict_holds(booked, || -> (r: Option<u64>) ensures r is None { None }, Some(debit), |debit: StoredDebit, units: u64| -> (r: bool) ensures r { true });
    let budget = v2_conflict_holds(over, || -> (r: Option<u64>) ensures r == Some(29u64) { Some(29) }, Some(debit), |debit: StoredDebit, units: u64| -> (r: bool) ensures r { true });
    assert(all && !receipt && !budget); // checks v2_conflict_holds_rule as stored_v2_conflict_holds with stored_holds::check_v2_conflict_holds in stored_certification::a_version_two_conflict_also_needs_its_budget_and_its_receipt
}

pub fn check_conservative_booking_answers(unbooked: &TurnReservation)
    requires !unbooked.settled, unbooked.observed == 30, unbooked.reserved_units == 20,
{
    let debit = StoredDebit { source: DebitSource::Conservative, units: 100, at: 0, owner_day: 0 };
    let covered = ConservativeBooking { debit, expected_units: 100, observed_units: 100 };
    let day = |debit: StoredDebit, units: u64| -> (r: bool) ensures r || !r { true };
    assert(!cma_usage::conservative_booking_answers(&covered, day));
    let unread = conflict_holds(unbooked, 29, None, day);
    let units = || -> (r: Option<u64>) ensures r is Some || r is None { Some(1) };
    assert(units.ensures((), Some(1u64)) && units.ensures((), None));
    assert(!cma_usage::single_units_answer(units));
    let over = v2_conflict_holds(unbooked, units, None, |debit: StoredDebit, units: u64| -> (r: bool) ensures r || !r { true });
    assert(!over);
}

/// The same booking has one answer.
proof fn a_conservative_booking_has_one_answer<B: FnOnce(StoredDebit, u64) -> bool>(
    booking: &ConservativeBooking, booked: B, one: bool, other: bool,
)
    requires
        cma_usage::conservative_booking_answers(booking, booked),
        cma_usage::conservative_booking_holds_rule(booking, booked, one),
        cma_usage::conservative_booking_holds_rule(booking, booked, other),
    ensures
        one == other,
{
}

/// The same conflict has one answer.
proof fn a_conflict_has_one_answer<B: FnOnce(StoredDebit, u64) -> bool>(
    reservation: &TurnReservation, final_units: u64, debit: Option<StoredDebit>, booked: B, one: bool, other: bool,
)
    requires
        cma_usage::stored_conflict_answers(reservation, final_units, debit, booked),
        cma_usage::stored_conflict_holds_rule(reservation, final_units, debit, booked, one),
        cma_usage::stored_conflict_holds_rule(reservation, final_units, debit, booked, other),
    ensures
        one == other,
{
}

/// The same version 2 conflict has one answer.
proof fn a_version_two_conflict_has_one_answer<U: FnOnce() -> Option<u64>, B: FnOnce(StoredDebit, u64) -> bool>(
    reservation: &TurnReservation, final_units: U, debit: Option<StoredDebit>, booked: B, one: bool, other: bool,
)
    requires
        cma_usage::v2_conflict_asks(reservation) ==> cma_usage::single_units_answer(final_units),
        cma_usage::v2_conflict_asks(reservation) ==> cma_usage::v2_conflict_answers(reservation, final_units, debit, booked),
        cma_usage::v2_conflict_holds_rule(reservation, final_units, debit, booked, one),
        cma_usage::v2_conflict_holds_rule(reservation, final_units, debit, booked, other),
    ensures
        one == other,
{
}

}
