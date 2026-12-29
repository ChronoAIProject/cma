verus! {

pub open spec fn cursor_valid(start: u64, stop: u64, cursor: u64) -> bool {
    start <= cursor <= stop && stop as int * 1_000 <= i64::MAX
        && (cursor == start || cursor == stop || cursor % 60 == 0)
}

pub open spec fn page_totals(a: &Allocation, seconds: int, q: (int, int, int, int, int)) -> bool {
    &&& q.0 == if a.running { seconds } else { 0 }
    &&& q.1 == a.cpu_millis * seconds
    &&& q.2 == a.memory_mib * seconds
    &&& q.3 == a.disk_gib * seconds
    &&& q.4 == if a.disk_gib > 0 { seconds } else { 0 }
}

pub open spec fn fact_totals(f: MinuteFact) -> (int, int, int, int, int) {
    (f.quantity.uptime_seconds as int, f.quantity.cpu_millis_seconds as int,
        f.quantity.memory_mib_seconds as int, f.quantity.disk_gib_seconds as int,
        f.retained_home_seconds as int)
}

pub open spec fn sum(facts: Seq<MinuteFact>) -> (int, int, int, int, int)
    decreases facts.len()
{
    if facts.len() == 0 {
        (0, 0, 0, 0, 0)
    } else {
        let before = sum(facts.drop_last());
        let after = fact_totals(facts.last());
        (before.0 + after.0, before.1 + after.1, before.2 + after.2,
            before.3 + after.3, before.4 + after.4)
    }
}

pub open spec fn fact_boundaries(start: u64, stop: u64, f: MinuteFact) -> bool {
    let b = f.bucket_start as int;
    &&& b % 60 == 0
    &&& b <= f.started_at < b + 60
    &&& f.started_at < f.ended_at <= stop
    &&& f.ended_at <= b + 60
    &&& (f.ended_at == stop || f.ended_at == b + 60)
    &&& f.part == b / 60 - start as int / 60
}

pub open spec fn page_prefix(start: u64, stop: u64, a: &Allocation, cursor: u64,
    facts: Seq<MinuteFact>, next: u64) -> bool {
    &&& next == if facts.len() == 0 { cursor } else { facts.last().ended_at }
    &&& forall |i: int| 0 <= i < facts.len() ==> {
        let f = #[trigger] facts[i];
        &&& fact_boundaries(start, stop, f)
        &&& f.started_at == if i == 0 { cursor } else { facts[i - 1].ended_at }
        &&& page_totals(a, f.ended_at as int - f.started_at, fact_totals(f))
    }
}

pub open spec fn overflow(start: u64, stop: u64, a: &Allocation) -> bool {
    let seconds = stop as int - start;
    a.cpu_millis * seconds > u64::MAX || a.memory_mib * seconds > u64::MAX
        || a.disk_gib * seconds > u64::MAX
}

pub open spec fn source_valid(start: u64, stop: u64, a: &Allocation, stored: &UsageTotals) -> bool {
    let seconds = stop as int - start;
    &&& stored.uptime_seconds == if a.running { seconds } else { 0 }
    &&& stored.cpu_millis_seconds == a.cpu_millis * seconds
    &&& stored.memory_mib_seconds == a.memory_mib * seconds
    &&& stored.disk_gib_seconds == a.disk_gib * seconds
    &&& (a.running || (a.cpu_millis == 0 && a.memory_mib == 0))
}

pub open spec fn projection_rule(start: u64, stop: u64, a: &Allocation, stored: &UsageTotals,
    cursor: u64, result: Result<Projection, UsageError>) -> bool {
    if !cursor_valid(start, stop, cursor) {
        result == Err(UsageError::InvalidTime)
    } else if overflow(start, stop, a) {
        result == Err(UsageError::Overflow)
    } else if !source_valid(start, stop, a, stored) {
        result == Err(UsageError::Conflict)
    } else {
        result matches Ok(p)
            && cursor <= p.next_second <= stop
            && p.facts@.len() <= 64
            && (p.next_second == stop || p.facts@.len() == 64)
            && p.complete == (p.next_second == stop)
            && page_prefix(start, stop, a, cursor, p.facts@, p.next_second)
            && page_totals(a, p.next_second as int - cursor, sum(p.facts@))
    }
}

proof fn minute_arithmetic(start: u64, next: u64, bucket: u64, end: u64, stop: u64)
    requires
        start <= next < stop,
        bucket == next / 60 * 60,
        end == if bucket as int + 60 <= stop { bucket as int + 60 } else { stop as int },
    ensures
        bucket % 60 == 0,
        bucket <= next < bucket as int + 60,
        next < end <= stop,
        end as int - next <= 60,
        bucket / 60 >= start / 60,
{
}

proof fn bounded_fact_quantity(a: &Allocation, seconds: u64)
    requires seconds <= 60
    ensures
        a.cpu_millis as int * seconds <= u64::MAX,
        a.memory_mib as int * seconds <= u64::MAX,
        a.disk_gib as int * seconds <= u64::MAX,
{
    assert(a.cpu_millis as int * seconds <= 60 * u32::MAX) by(nonlinear_arith)
        requires seconds <= 60, 0 <= a.cpu_millis <= u32::MAX;
    assert(a.memory_mib as int * seconds <= 60 * u32::MAX) by(nonlinear_arith)
        requires seconds <= 60, 0 <= a.memory_mib <= u32::MAX;
    assert(a.disk_gib as int * seconds <= 60 * u32::MAX) by(nonlinear_arith)
        requires seconds <= 60, 0 <= a.disk_gib <= u32::MAX;
}

proof fn extend_page(start: u64, stop: u64, a: &Allocation, cursor: u64,
    facts: Seq<MinuteFact>, next: u64, f: MinuteFact)
    requires
        page_prefix(start, stop, a, cursor, facts, next),
        fact_boundaries(start, stop, f),
        f.started_at == next,
        page_totals(a, f.ended_at as int - next, fact_totals(f)),
    ensures page_prefix(start, stop, a, cursor, facts.push(f), f.ended_at),
{
}

proof fn extend_totals(a: &Allocation, cursor: u64, facts: Seq<MinuteFact>, next: u64, f: MinuteFact)
    requires
        page_totals(a, next as int - cursor, sum(facts)),
        page_totals(a, f.ended_at as int - next, fact_totals(f)),
    ensures
        page_totals(a, f.ended_at as int - cursor, sum(facts.push(f))),
{
    let extended = facts.push(f);
    assert(extended.drop_last() =~= facts);
    reveal_with_fuel(sum, 2);
    vstd::arithmetic::mul::lemma_mul_is_distributive_add(a.cpu_millis as int,
        next as int - cursor, f.ended_at as int - next);
    vstd::arithmetic::mul::lemma_mul_is_distributive_add(a.memory_mib as int,
        next as int - cursor, f.ended_at as int - next);
    vstd::arithmetic::mul::lemma_mul_is_distributive_add(a.disk_gib as int,
        next as int - cursor, f.ended_at as int - next);
}

}
