use cma_sandbox_adapter::hosted_attachment_ready_policy::*;
use vstd::prelude::*;

verus! {

pub fn declaration_text() {
    let at_limit = retained_ready_text_allowed(Some(4_096));
    let over_limit = retained_ready_text_allowed(Some(4_097));
    let non_text = retained_ready_text_allowed(None);
    assert(at_limit && !over_limit && !non_text); // checks retained_ready_text_rule with retained_attachment_ready::declaration_text in retained_attachment_ready::real_ready_decode_checks_stream_digest_and_all_cursor_edges
}

pub fn actual_evidence() {
    let initial = retained_ready_evidence_allowed(19, None, 0, 1, 0, None);
    let wrong_stream = retained_ready_evidence_allowed(19, Some(20), 0, 1, 0, None);
    let gap = retained_ready_evidence_allowed(19, Some(19), 0, 2, 0, None);
    let missing_digest = retained_ready_evidence_allowed(19, Some(19), 3, 4, 5, None);
    assert(initial && !wrong_stream && !gap && !missing_digest); // checks retained_ready_evidence_rule with retained_attachment_ready::actual_evidence in retained_attachment_ready::real_ready_decode_checks_stream_digest_and_all_cursor_edges
}

pub fn exact_cursor() {
    let accepted = retained_ready_cursor(13, Some(13), 4);
    let wrong = retained_ready_cursor(13, Some(12), 4);
    let missing = retained_ready_cursor(13, None, 4);
    assert(accepted == Some(3) && wrong is None && missing is None); // checks retained_ready_cursor_rule with retained_attachment_ready::exact_cursor in retained_attachment_ready::real_ready_decode_checks_stream_digest_and_all_cursor_edges
}

pub fn keep_pinned_stream() {
    let stable = pinned_ready_stream_matches(13, 13);
    let changed = pinned_ready_stream_matches(13, 12);
    assert(stable && !changed); // checks pinned_ready_stream_rule with retained_attachment_ready::keep_pinned_stream in retained_attachment_ready::real_ready_decode_checks_stream_digest_and_all_cursor_edges
}

}
