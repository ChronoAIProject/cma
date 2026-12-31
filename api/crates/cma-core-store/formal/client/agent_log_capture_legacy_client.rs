use cma_core_store::agent_log_segments::capture_legacy::rules::{
    admits_full_capture, capture_complete, capture_row, observe_generation, observed_bytes,
    Generation,
};
use vstd::prelude::*;

verus! {

fn full_capture_includes_the_exact_limit() {
    let last = admits_full_capture(10, 10);
    let extra = admits_full_capture(11, 10);
    assert(last && !extra); // checks legacy_capture_admission_rule with full_capture_includes_the_exact_limit in agent_log_capture_legacy::legacy_capture_qualifies_complete_original_rows
}

fn each_original_row_advances_to_its_exact_position() {
    proof {
        reveal_strlit("agt_fixture");
        reveal_strlit("agt_other");
    }
    let next = capture_row("agt_fixture", "agt_fixture", 4, 5, 6, 5);
    let extra = capture_row("agt_fixture", "agt_fixture", 5, 6, 6, 5);
    let wrong = capture_row("agt_fixture", "agt_other", 4, 5, 6, 5);
    let gap = capture_row("agt_fixture", "agt_fixture", 4, 6, 6, 6);
    assert(next == Some(5i64) && extra == None && wrong == None && gap == None); // checks legacy_capture_row_rule with each_original_row_advances_to_its_exact_position in agent_log_capture_legacy::legacy_capture_qualifies_complete_original_rows
}

fn capture_is_complete_only_at_the_retained_end() {
    let exact = capture_complete(5, 5);
    let short = capture_complete(4, 5);
    let extra = capture_complete(6, 5);
    assert(exact && !short && !extra); // checks legacy_capture_complete_rule with capture_is_complete_only_at_the_retained_end in agent_log_capture_legacy::legacy_capture_qualifies_complete_original_rows
}

fn opening_and_retirement_keep_independent_maxima() {
    let opened = observe_generation(4, 2, Generation::Opened(7));
    let retired = observe_generation(4, 2, Generation::Retired(3));
    let older = observe_generation(4, 2, Generation::Opened(1));
    assert(opened == (7u64, 2u64) && retired == (4u64, 3u64) && older == (4u64, 2u64)); // checks legacy_capture_generation_rule with opening_and_retirement_keep_independent_maxima in agent_log_capture_legacy::legacy_capture_qualifies_complete_original_rows
}

fn a_returned_row_reports_its_exact_size(row: &[u8]) {
    let returned = observed_bytes(Some(row));
    let end = observed_bytes(None);
    assert(returned == Some(row@.len() as usize) && end is None); // checks legacy_observed_row_rule with a_returned_row_reports_its_exact_size in agent_log_capture_legacy::a_returned_row_reports_its_size_and_the_end_reports_none
}

}
