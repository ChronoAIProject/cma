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


pub open spec fn group_limit_rule(groups: usize, full: bool) -> bool {
    full == (1024 <= groups)
}

pub open spec fn summary_window_rule(elapsed_ns: u128, ready: bool) -> bool {
    ready == (10_000_000_000 <= elapsed_ns)
}

pub open spec fn cap_counter(value: int) -> int {
    if value <= u64::MAX as int { value } else { u64::MAX as int }
}

pub open spec fn bounded_micros_rule(whole_us: u128, micros: u64) -> bool {
    micros as int == cap_counter(whole_us as int)
}

pub open spec fn sample_totals_rule(
    before: Totals, after: Totals, micros: u64, docs: Option<u64>,
    failed: bool, command: bool, outcome_known: bool,
) -> bool {
    &&& after.count as int == cap_counter(before.count as int + 1)
    &&& after.total_us as int == cap_counter(before.total_us as int + micros as int)
    &&& after.max_us >= before.max_us && after.max_us >= micros
    &&& (after.max_us == before.max_us || after.max_us == micros)
    &&& after.docs as int == cap_counter(before.docs as int + docs.unwrap_or(0) as int)
    &&& after.docs_known as int == cap_counter(before.docs_known as int + if docs is Some { 1int } else { 0int })
    &&& after.outcomes_unknown as int == cap_counter(
        before.outcomes_unknown as int + if command && !outcome_known { 1int } else { 0int },
    )
    &&& after.failures as int == cap_counter(before.failures as int + if failed { 1int } else { 0int })
    &&& after.duration_buckets@ == before.duration_buckets@
}


pub open spec fn command_label_rule(name: &str, label: &str) -> bool {
    let published = seq![
        "hello"@, "ping"@, "aggregate"@, "count"@, "distinct"@, "find"@, "getMore"@,
        "killCursors"@, "insert"@, "update"@, "delete"@, "findAndModify"@,
        "commitTransaction"@, "abortTransaction"@, "listCollections"@, "listIndexes"@,
        "collMod"@, "createIndexes"@, "create"@, "drop"@, "dropDatabase"@,
    ];
    label@ == if published.contains(name@) { name@ } else { "other"@ }
}

pub open spec fn exception_label_rule(kind: &str, label: &str) -> bool {
    let labels = Map::empty()
        .insert("Authentication"@, "authentication"@)
        .insert("Bson"@, "bson"@)
        .insert("BsonDeserialization"@, "bson"@)
        .insert("BsonSerialization"@, "bson"@)
        .insert("Command"@, "command"@)
        .insert("ConnectionPoolCleared"@, "pool_cleared"@)
        .insert("DnsResolve"@, "dns"@)
        .insert("InvalidResponse"@, "invalid_response"@)
        .insert("Io"@, "io"@)
        .insert("ServerSelection"@, "server_selection"@)
        .insert("Transaction"@, "transaction"@)
        .insert("Write"@, "write"@);
    label@ == if labels.dom().contains(kind@) { labels[kind@] } else { "other"@ }
}


pub open spec fn connection_id_rule(value: i64, id: Option<u32>) -> bool {
    match id {
        Some(number) => number as int == value as int,
        None => value < 0 || value as int > u32::MAX as int,
    }
}

pub open spec fn connection_port_rule(value: i64, port: Option<u16>) -> bool {
    match port {
        Some(number) => number as int == value as int,
        None => value < 0 || value as int > u16::MAX as int,
    }
}


pub open spec fn pool_checkout_rule(
    tracking_incomplete: bool,
    tracked_count: usize,
    tracking_limit: usize,
    server_occupancy: usize,
    server_limit: u32,
    result: (&str, bool),
) -> bool {
    &&& result.1 == (tracked_count < tracking_limit)
    &&& result.0@ == if tracking_incomplete || tracked_count >= tracking_limit {
        "unknown"@
    } else if server_occupancy as int + 1 >= server_limit {
        "at_limit"@
    } else {
        "below_limit"@
    }
}


pub open spec fn pool_latency_index(micros: int) -> int {
    (if micros > 1_000 { 1int } else { 0int })
        + (if micros > 5_000 { 1int } else { 0int })
        + (if micros > 25_000 { 1int } else { 0int })
        + (if micros > 100_000 { 1int } else { 0int })
        + (if micros > 250_000 { 1int } else { 0int })
        + (if micros > 1_000_000 { 1int } else { 0int })
}

pub open spec fn pool_latency_bucket_rule(micros: u64, index: usize) -> bool {
    index <= 6 && index as int == pool_latency_index(micros as int)
}

pub open spec fn pool_latency_sample_rule(
    before: PoolLatencySample, after: PoolLatencySample, whole_us: u128, failed: bool,
) -> bool {
    let micros = cap_counter(whole_us as int);
    let index = pool_latency_index(micros);
    &&& after.count as int == cap_counter(before.count as int + 1)
    &&& after.failures as int == cap_counter(before.failures as int + if failed { 1int } else { 0int })
    &&& after.total_us as int == cap_counter(before.total_us as int + micros)
    &&& after.max_us >= before.max_us && after.max_us as int >= micros
    &&& (after.max_us == before.max_us || after.max_us as int == micros)
    &&& after.buckets@ == before.buckets@.update(index, cap_counter(before.buckets@[index] as int + 1) as u64)
}

pub open spec fn wake_delay_rule(lag_ns: u128, delay: u32) -> bool {
    &&& 0 < delay <= 1_000_000_000
    &&& delay as int + (lag_ns as int % 1_000_000_000) == 1_000_000_000
}

pub open spec fn diagnostic_sample_ordinal_rule(previous: u64, cadence: u64, result: (u64, bool)) -> bool {
    let ordinal = (previous as int + 1) % 18_446_744_073_709_551_616int;
    &&& result.0 as int == ordinal
    &&& (cadence == 0 ==> result.1 == (ordinal == 0))
    &&& (cadence > 0 ==> result.1 == (ordinal % cadence as int == 0))
}

pub open spec fn diagnostic_retention_rule(pending: usize, limit: usize, untracked: u64, result: (bool, u64)) -> bool {
    &&& (result.0 <==> pending < limit)
    &&& result.1 as int == cap_counter(untracked as int + if result.0 { 0int } else { 1int })
}

pub open spec fn diagnostic_detail_rule(
    sampled: bool, elapsed_ns: u128, slow_at_ns: u128, failed: bool, result: (bool, bool),
) -> bool {
    &&& (!result.0 <==> !sampled && elapsed_ns < slow_at_ns && !failed)
    &&& (result.1 <==> result.0 && !sampled)
}

} // verus!
