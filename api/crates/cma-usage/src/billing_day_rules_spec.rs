verus! {

pub open spec fn billing_day_slice_rule(from: u64, end: u64, slice: Option<BillingDaySlice>) -> bool {
    let midnight = (1 + from as int / 86_400) * 86_400;
    &&& (slice.is_some() == (from < end))
    &&& (slice matches Some(value) ==> {
        &&& value.from == from
        &&& from < value.to <= end
        &&& value.to as int <= midnight
        &&& (value.to == end || value.to as int == midnight)
        &&& value.timestamp as int + 1 == value.to as int
    })
}

}
