verus! {

pub open spec fn cold_allocation_admission_rule(
    states: usize, range: Range, out: ColdAllocationAdmission,
) -> bool {
    let elapsed = range.to as int - range.from as int;
    let allowed = states <= 200 && range.to <= i64::MAX as u64 && elapsed <= 2_592_000;
    let substantial = states > 0 && elapsed > 86_400;
    &&& ((out is Busy) == !allowed)
    &&& ((out is Decline) == (allowed && !substantial))
    &&& ((out is Prepare) == (allowed && substantial))
}

pub open spec fn cold_allocation_slice_end_rule(from: u64, through: u64, end: u64) -> bool {
    let midnight = (from as int / 86_400 + 1) * 86_400;
    &&& from < end <= through
    &&& end as int <= midnight
    &&& (end == through || end as int == midnight)
}

pub open spec fn cold_allocation_slice_prefix(range: Range, covered: u64, slices: Seq<Range>) -> bool {
    &&& (slices.len() == 0 ==> covered == range.from)
    &&& (slices.len() > 0 ==> slices.first().from == range.from && slices.last().to == covered)
    &&& forall |index: int| 0 <= index < slices.len() ==> {
        let slice = #[trigger] slices[index];
        &&& cold_allocation_slice_end_rule(slice.from, range.to, slice.to)
        &&& (index > 0 ==> slices[index - 1].to == slice.from)
    }
}

pub open spec fn cold_allocation_slices_rule(range: Range, slices: Seq<Range>) -> bool {
    cold_allocation_slice_prefix(range, range.to, slices)
}

pub open spec fn cold_allocation_day_rule(timestamp: u64, day: i64) -> bool {
    day as int == (timestamp as int / 86_400) * 86_400
}

pub open spec fn cold_allocation_event_rule(started: u64, ended: u64, slice: Range, selected: bool) -> bool {
    let overlaps = slice.from < ended && started < slice.to;
    let is_start_marker = started == ended && started == slice.from && slice.from < slice.to;
    selected == (overlaps || is_start_marker)
}

pub open spec fn cold_allocation_output_rule(
    kind: ColdAllocationOutput, total: usize, additional: usize, out: (usize, bool),
) -> bool {
    let exact = total as int + additional as int;
    let cap = if kind is Expectations { 100_000int } else { 67_108_864int };
    &&& out.0 as int == if exact <= usize::MAX as int { exact } else { usize::MAX as int }
    &&& out.1 == (exact <= cap)
}

pub open spec fn cold_allocation_cache_outcome_rule(
    cached: usize, states: usize, days: usize, out: ColdAllocationCacheOutcome,
) -> bool {
    &&& ((out is Prepared) == (cached == 0))
    &&& ((out is Reused) == (cached > 0 && cached as int == states as int * days as int))
    &&& ((out is Repaired) == (cached > 0 && cached as int != states as int * days as int))
}

pub open spec fn cold_allocation_group_missing_rule(cached: Seq<bool>, missing: bool) -> bool {
    missing == (exists|index: int| 0 <= index < cached.len() && !(#[trigger] cached[index]))
}

pub open spec fn cold_allocation_cache_write_rule<Key, Projection>(
    retained: Option<Key>, prepared: Option<Projection>, out: ColdAllocationCacheWrite<Projection>,
) -> bool {
    &&& ((out is Keep) == retained.is_some())
    &&& ((out is Missing) == (retained.is_none() && prepared.is_none()))
    &&& ((out is Publish) == (retained.is_none() && prepared.is_some()))
    &&& (out matches ColdAllocationCacheWrite::Publish(projection) ==> prepared == Some(projection))
}

}
