use billing_payload::billing_day_rules::billing_day_slice;
use vstd::prelude::*;

verus! {

pub fn midnight_uses_the_last_second_of_each_slice() {
    let first = billing_day_slice(86_390, 86_410).unwrap();
    let second = billing_day_slice(86_400, 86_410).unwrap();
    let empty = billing_day_slice(86_410, 86_410);
    assert(first.from == 86_390 && first.to == 86_400 && first.timestamp == 86_399 // checks billing_day_slice_rule as billing_day_slice with billing_day_rules::midnight_uses_the_last_second_of_each_slice in billing_day_rules::midnight_uses_the_last_second_of_each_slice
        && second.from == 86_400 && second.to == 86_410 && second.timestamp == 86_409
        && empty.is_none());
}

}
