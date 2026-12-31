use cma_usage::booking_day_check;
use vstd::prelude::*;

verus! {

pub fn check_booking_lookup() {
    let debit = booking_day_check(100, 100, 86_400, 1);
    assert(debit.is_some()); // checks booking_day_check_rule as stored_booking_lookup with check_booking_lookup in store::budget::certification::tests::stored_booking_uses_debit_amount_and_calendar_day
    let debit = debit.unwrap();
    assert(debit.booked_at == 86_400u64);

    let changed = booking_day_check(100, 101, 86_400, 1);
    assert(changed.is_none());
}

pub fn check_attributed_booking() {
    let debit = booking_day_check(100, 100, 86_400, 1).unwrap();
    let valid = debit.matches(Some(1), 86_400);
    assert(valid); // checks attributed_booking_rule as stored_booking_day with check_attributed_booking in store::budget::certification::tests::stored_booking_uses_debit_amount_and_calendar_day

    let wrong_day = debit.matches(Some(0), 86_400);
    assert(!wrong_day);
    let future_observation = debit.matches(Some(1), 86_401);
    assert(!future_observation);
    let missing_attribution = debit.matches(None, 86_400);
    assert(!missing_attribution);
}

}
