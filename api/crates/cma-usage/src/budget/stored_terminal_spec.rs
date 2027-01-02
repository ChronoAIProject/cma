verus! {

pub open spec fn present_debit_rule<T, E>(
    decoded: Result<T, E>, result: Result<Option<T>, E>,
) -> bool {
    match result {
        Ok(Some(debit)) => decoded == Ok(debit),
        Ok(None) => false,
        Err(error) => decoded == Err(error),
    }
}

pub open spec fn v2_parent_rule(
    cohort: &str, generation: Option<u64>, shard: Option<u16>, result: bool,
) -> bool {
    result <==> {
        &&& crate::completeness_contract::text_valid(cohort@)
        &&& (generation matches Some(value) && value > 0)
        &&& match shard {
            Some(value) => value < PLATFORM_COUNTER_COUNT,
            None => true,
        }
    }
}

pub open spec fn conservative_booking_covers_rule(
    booking: &ConservativeBooking, result: bool,
) -> bool {
    result <==> booking.observed_units <= booking.debit.units
}

pub open spec fn lacks_final_usage(reservation: &TurnReservation) -> bool {
    !reservation.final_usage_known && reservation.final_model_calls is None
}

pub open spec fn v2_enrollment_rule(reservation: &TurnReservation, result: bool) -> bool {
    result <==> {
        &&& lacks_final_usage(reservation)
        &&& !reservation.settled
        &&& reservation.observed <= reservation.reserved_units
    }
}

pub open spec fn retained_conservative_booking(
    reservation: &TurnReservation, debit: StoredDebit, booking: ConservativeBooking,
) -> bool {
    &&& booking.debit == debit
    &&& booking.expected_units == reservation.reserved_units
    &&& booking.observed_units == reservation.observed
}

pub open spec fn v2_awaiting_booking_rule(
    reservation: &TurnReservation, debit: StoredDebit, result: Option<ConservativeBooking>,
) -> bool {
    let may_read_debit = reservation.settled && lacks_final_usage(reservation) && debit.source is Conservative;
    match result {
        Some(booking) => may_read_debit && retained_conservative_booking(reservation, debit, booking),
        None => !may_read_debit,
    }
}

pub open spec fn stored_pending_rule(reservation: &TurnReservation, final_units: u64, result: bool) -> bool {
    result <==> {
        &&& lacks_final_usage(reservation)
        &&& !reservation.settled
        &&& reservation.observed <= final_units <= reservation.reserved_units
        &&& reservation.reserved_units <= i64::MAX as u64
    }
}

pub open spec fn v2_conflict_budget_rule(reservation: &TurnReservation, result: bool) -> bool {
    result <==> reservation.observed <= reservation.reserved_units
}

pub open spec fn stored_conflict_rule(
    reservation: &TurnReservation, final_units: u64, debit: Option<StoredDebit>, result: ConflictPlan,
) -> bool {
    let eligible = lacks_final_usage(reservation)
        && final_units < reservation.observed && final_units <= reservation.reserved_units;
    let unbooked = eligible && !reservation.settled && debit is None;
    let booked = eligible && reservation.settled && (debit matches Some(value) && value.source is Conservative);
    match result {
        ConflictPlan::Refuse => !unbooked && !booked,
        ConflictPlan::AcceptUnbooked => unbooked,
        ConflictPlan::CheckBooking(booking) => booked && (debit matches Some(value)
            && retained_conservative_booking(reservation, value, booking)),
    }
}

#[verifier::prophetic]
pub open spec fn conservative_booking_holds_rule<B: FnOnce(StoredDebit, u64) -> bool>(
    booking: &ConservativeBooking, booked: B, result: bool,
) -> bool {
    exists |day: bool| #[trigger] booked.ensures((booking.debit, booking.expected_units), day)
        && result == (day && conservative_booking_covers_rule(booking, true))
}

#[verifier::prophetic]
pub open spec fn stored_conflict_holds_rule<B: FnOnce(StoredDebit, u64) -> bool>(
    reservation: &TurnReservation, final_units: u64, debit: Option<StoredDebit>, booked: B, result: bool,
) -> bool {
    exists |plan: ConflictPlan| #[trigger] stored_conflict_rule(reservation, final_units, debit, plan)
        && match plan {
            ConflictPlan::Refuse => !result,
            ConflictPlan::AcceptUnbooked => result,
            ConflictPlan::CheckBooking(booking) => conservative_booking_holds_rule(&booking, booked, result),
        }
}

#[verifier::prophetic]
pub open spec fn v2_conflict_holds_rule<U: FnOnce() -> Option<u64>, B: FnOnce(StoredDebit, u64) -> bool>(
    reservation: &TurnReservation, final_units: U, debit: Option<StoredDebit>, booked: B, result: bool,
) -> bool {
    if v2_conflict_budget_rule(reservation, true) {
        exists |certified: Option<u64>| #[trigger] final_units.ensures((), certified) && match certified {
            Some(units) => stored_conflict_holds_rule(reservation, units, debit, booked, result),
            None => !result,
        }
    } else {
        !result
    }
}

// The accounting day of a booking can be compared, with one answer.
#[verifier::prophetic]
pub open spec fn conservative_booking_answers<B: FnOnce(StoredDebit, u64) -> bool>(booking: &ConservativeBooking, booked: B) -> bool {
    booked.requires((booking.debit, booking.expected_units))
        && single_day_answer(booked, booking)
}

// Only a conflict that checks its booking compares the accounting day.
#[verifier::prophetic]
pub open spec fn stored_conflict_answers<B: FnOnce(StoredDebit, u64) -> bool>(
    reservation: &TurnReservation, final_units: u64, debit: Option<StoredDebit>, booked: B,
) -> bool {
    forall |booking: ConservativeBooking| #[trigger] stored_conflict_rule(reservation, final_units, debit, ConflictPlan::CheckBooking(booking))
        ==> conservative_booking_answers(&booking, booked)
}

// The certified usage is read only within the budget.
pub open spec fn v2_conflict_asks(reservation: &TurnReservation) -> bool {
    v2_conflict_budget_rule(reservation, true)
}

// The certified usage is read with one result.
#[verifier::prophetic]
pub open spec fn single_units_answer<U: FnOnce() -> Option<u64>>(final_units: U) -> bool {
    forall |a: Option<u64>, b: Option<u64>| #[trigger] final_units.ensures((), a) && #[trigger] final_units.ensures((), b) ==> a == b
}

// Only a certified usage leads to the booking.
#[verifier::prophetic]
pub open spec fn v2_conflict_answers<U: FnOnce() -> Option<u64>, B: FnOnce(StoredDebit, u64) -> bool>(
    reservation: &TurnReservation, final_units: U, debit: Option<StoredDebit>, booked: B,
) -> bool {
    forall |units: u64| #[trigger] final_units.ensures((), Some(units)) ==> stored_conflict_answers(reservation, units, debit, booked)
}

// The accounting day of a booking is compared with one answer.
#[verifier::prophetic]
pub open spec fn single_day_answer<B: FnOnce(StoredDebit, u64) -> bool>(booked: B, booking: &ConservativeBooking) -> bool {
    !(booked.ensures((booking.debit, booking.expected_units), true) && booked.ensures((booking.debit, booking.expected_units), false))
}

}
