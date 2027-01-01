verus! {

pub open spec fn applied_booking_rule(
    reservation: &TurnReservation, final_units: u64, receipt_calls: u64, debit: StoredDebit,
    correction: i64, result: Option<AppliedBooking>,
) -> bool {
    let completed = reservation.settled && reservation.final_usage_known
        && reservation.final_model_calls == Some(receipt_calls) && reservation.observed == final_units;
    let secured = debit.source is Conservative || final_units <= reservation.reserved_units;
    match result {
        Some(plan) => {
            &&& completed && secured
            &&& plan.debit == debit
            &&& plan.final_units == final_units
            &&& plan.correction == correction
            &&& match debit.source {
                DebitSource::Certified => plan.expected_units == final_units,
                DebitSource::Conservative => plan.expected_units == reservation.reserved_units,
            }
        },
        None => !(completed && secured),
    }
}

pub open spec fn applied_correction_rule(booking: &AppliedBooking, result: bool) -> bool {
    result <==> {
        &&& booking.final_units <= i64::MAX as u64
        &&& booking.debit.units <= i64::MAX as u64
        &&& booking.debit.units as int + booking.correction as int == booking.final_units as int
    }
}

#[verifier::prophetic]
pub open spec fn applied_booking_holds_rule<B: FnOnce(StoredDebit, u64) -> bool>(
    reservation: &TurnReservation, final_units: u64, receipt_calls: u64, debit: StoredDebit,
    correction: i64, booked: B, result: bool,
) -> bool {
    exists |plan: Option<AppliedBooking>|
        #[trigger] applied_booking_rule(reservation, final_units, receipt_calls, debit, correction, plan)
            && match plan {
                Some(plan) => exists |day: bool| #[trigger] booked.ensures((plan.debit, plan.expected_units), day)
                    && result == (day && applied_correction_rule(&plan, true)),
                None => !result,
            }
}

// The accounting day is compared only for a booking plan, with one answer.
#[verifier::prophetic]
pub open spec fn applied_booking_answers<B: FnOnce(StoredDebit, u64) -> bool>(
    reservation: &TurnReservation, final_units: u64, receipt_calls: u64, debit: StoredDebit, correction: i64, booked: B,
) -> bool {
    forall |plan: AppliedBooking| #[trigger] applied_booking_rule(reservation, final_units, receipt_calls, debit, correction, Some(plan))
        ==> booked.requires((plan.debit, plan.expected_units))
            && single_plan_answer(booked, &plan)
}

// The accounting day of a plan is compared with one answer.
#[verifier::prophetic]
pub open spec fn single_plan_answer<B: FnOnce(StoredDebit, u64) -> bool>(booked: B, plan: &AppliedBooking) -> bool {
    !(booked.ensures((plan.debit, plan.expected_units), true) && booked.ensures((plan.debit, plan.expected_units), false))
}

}
