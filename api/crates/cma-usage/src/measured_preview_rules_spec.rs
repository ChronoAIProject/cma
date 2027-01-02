use crate::measured_index_reader_rules::{measured_index_single_answer, measured_index_single_answer_ready};

verus! {
pub open spec fn measured_preview_window_rule(from: u64, to: u64, window: Option<(u64, u64)>) -> bool {
    let lower = from as int * 1000;
    let upper = to as int * 1000;
    &&& (window.is_some() == (lower <= u64::MAX && upper <= u64::MAX))
    &&& (window matches Some((start, end)) ==> start as int == lower && end as int == upper)
}

pub open spec fn measured_preview_fetch_rule(rows: i64, limit: i64) -> bool {
    limit as int == rows as int + 1
}

pub open spec fn measured_preview_scan_rule(
    rows: usize, bytes: usize, row_limit: usize, byte_limit: usize, allowed: bool,
) -> bool {
    allowed == (rows <= row_limit && bytes <= byte_limit)
}

pub open spec fn measured_preview_retain_rule<T>(
    conflict: bool, sample: Option<&T>, write: RetainedSampleWrite,
) -> bool {
    &&& ((write is AddConflict) == conflict)
    &&& ((write is SetSample) == (!conflict && sample.is_none()))
    &&& ((write is ReplaceAndRefuse) == (!conflict && sample.is_some()))
}

pub open spec fn measured_preview_conflict_rule(
    check: Result<(), EvidenceError>, distinct: bool,
) -> bool {
    distinct == (check matches Err(EvidenceError::ConflictingObservation))
}

pub open spec fn measured_preview_in_window_rule(from: u64, to: u64, timestamp: u64, covered: bool) -> bool {
    covered == (from <= timestamp < to)
}

#[verifier::prophetic]
pub open spec fn measured_preview_select_series_rule<E, Compare: FnOnce() -> Result<bool, E>>(
    from: u64, to: u64, timestamp: u64, compare: Compare, selected: Result<bool, E>,
) -> bool {
    if from <= timestamp && timestamp < to {
        measured_index_single_answer(compare, selected)
    } else {
        selected == Ok(false)
    }
}

pub open spec fn measured_preview_disputed_rule<T>(conflicts: &[T], disputed: bool) -> bool {
    disputed == (conflicts@.len() != 0)
}

pub open spec fn measured_preview_status_rule(intervals: usize, status: &str) -> bool {
    &&& (intervals == 0 ==> status@ == "no_interval_coverage"@)
    &&& (intervals > 0 ==> status@ == "preview"@)
}

pub open spec fn measured_preview_reason(reason: Unresolved) -> Seq<char> {
    match reason {
        Unresolved::Attribution => "attribution"@,
        Unresolved::Coverage => "coverage"@,
        Unresolved::CounterReset => "counter_reset"@,
        Unresolved::Precision => "precision"@,
        Unresolved::Disputed => "disputed"@,
    }
}

pub open spec fn measured_preview_interval_rule(
    interval: Result<Quantity, Unresolved>, output: PreviewInterval,
) -> bool {
    match output {
        PreviewInterval::Cpu { significand, exponent } =>
            interval matches Ok(Quantity::Cpu(value))
                && value.significand == significand && value.exponent == exponent,
        PreviewInterval::Bytes(count) =>
            interval matches Ok(Quantity::ByteMilliseconds(value)) && value == count,
        PreviewInterval::Unresolved(reason) =>
            interval matches Err(why) && reason@ == measured_preview_reason(why),
    }
}
}
