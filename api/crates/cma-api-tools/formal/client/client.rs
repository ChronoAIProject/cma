use cma_api_tools::{
    classify_frame, document_request_body_limit, rate_admission, rate_window_live,
    valid_capability_suffix, Frame,
};
use vstd::prelude::*;

verus! {
    pub fn check_document_body_budget() {
        let result = document_request_body_limit(1_048_576);
        assert(result == Some(6_307_840)); // checks document_body_budget with check_document_body_budget in document_request_limits_are_exact
        let overflowing = document_request_body_limit(usize::MAX);
        assert(overflowing.is_none());
    }

    pub fn check_frame_rule() {
        let result = classify_frame(16_385, false, false, 0, false, false);
        assert(result == Frame::TooLarge); // checks frame_rule with check_frame_rule in envelope_size_precedes_frame_refusal
        let boundary = classify_frame(16_384, false, true, 128, true, true);
        assert(boundary == Frame::Accepted);
        let too_long = classify_frame(16_384, false, true, 129, true, true);
        assert(too_long == Frame::InvalidRequest);
    }

    pub fn check_rate_admission() {
        let last = rate_admission(1_024, Some(59));
        assert(last == Some(60)); // checks rate_rule with check_rate_admission in capability_limit_preserves_rate_error
        let exhausted = rate_admission(1, Some(60));
        assert(exhausted.is_none());
        let absent = rate_admission(1_024, None);
        assert(absent.is_none());
        let new_window = rate_admission(1_023, None);
        assert(new_window == Some(1));
    }

    pub fn check_rate_window() {
        let because_live = rate_window_live(59_999_999_999);
        assert(because_live); // checks window_rule with check_rate_window in capability_limit_preserves_rate_error
        let expired = rate_window_live(60_000_000_000);
        assert(!expired);
    }

    pub fn check_capability_suffix() {
        let lower = valid_capability_suffix(&[b'f'; 64]);
        assert(lower); // checks capability_suffix_rule with check_capability_suffix in capability_rejects_noncanonical_hex
        let letters: [u8; 64] = [b'F'; 64];
        let upper = valid_capability_suffix(&letters);
        assert(letters@[0] == 70);
        assert(!upper);
    }

}
