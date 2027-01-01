use crate::agent_log_reader_rules::permits_segment_range;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("range_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SegmentPage {
    Overflow,
    Conflict,
    Read { after: i64, end: i64 },
}

/// Preserve conversion precedence and choose the last row allowed for this page.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures segment_page_rule(after, through, limit, captured, maximum, result),
))]
pub fn segment_page(
    after: u64,
    through: u64,
    limit: u16,
    captured: i64,
    maximum: i64,
) -> SegmentPage {
    if after > i64::MAX as u64 || through > i64::MAX as u64 {
        return SegmentPage::Overflow;
    }
    let after = after as i64;
    let through = through as i64;
    if !permits_segment_range(after, through, captured, maximum) {
        return SegmentPage::Conflict;
    }
    let end = after + (through - after).min(i64::from(limit));
    SegmentPage::Read { after, end }
}
