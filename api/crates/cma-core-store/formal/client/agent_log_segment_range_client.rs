use cma_core_store::agent_log_segments::reads::range::{segment_page, SegmentPage};
use vstd::prelude::*;

verus! {

fn page_admission_checks_signed_width_and_returns_the_exact_cutoff() {
    let overflow = segment_page(u64::MAX, 5, 1, 6, 7);
    let beyond_head = segment_page(0, 7, 1, 6, 7);
    let beyond_ceiling = segment_page(0, 8, 1, 10, 7);
    let truncated = segment_page(3, 5, 1, 6, 7);
    let full = segment_page(3, 5, 2, 6, 7);
    let empty = segment_page(3, 5, 0, 6, 7);
    assert(overflow is Overflow && beyond_head is Conflict && beyond_ceiling is Conflict // checks segment_page_rule with page_admission_checks_signed_width_and_returns_the_exact_cutoff in agent_log_segment_range::signed_conversion_and_page_ceiling_precede_the_first_source_read
        && (truncated matches SegmentPage::Read { after: 3, end: 4 })
        && (full matches SegmentPage::Read { after: 3, end: 5 })
        && (empty matches SegmentPage::Read { after: 3, end: 3 }));
}

}
