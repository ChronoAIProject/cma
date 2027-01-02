verus! {

pub open spec fn visitor_day_bounds_rule(timestamp: u64, result: (u64, Option<u64>)) -> bool {
    let (day, midnight) = result;
    let start = day as int * 86_400;
    let end = start + 86_400;
    start <= timestamp < end
        && match midnight {
            Some(seconds) => seconds as int == end,
            None => end > u64::MAX,
        }
}

}
