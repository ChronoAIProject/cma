verus! {

pub open spec fn duration_bucket_rule(nanos: u128, index: usize) -> bool {
    let limits = seq![
        1_000_000int, 5_000_000, 10_000_000, 25_000_000, 50_000_000,
        100_000_000, 250_000_000, 500_000_000, 1_000_000_000, 5_000_000_000,
    ];
    &&& index <= limits.len()
    &&& (index == limits.len() || nanos <= limits[index as int])
    &&& (index == 0 || nanos > limits[index as int - 1])
}

pub open spec fn follow_window_rule(until_us: u64, event_us: u64, emit: bool) -> bool {
    emit == (0 < until_us && event_us <= until_us)
}

} // verus!
