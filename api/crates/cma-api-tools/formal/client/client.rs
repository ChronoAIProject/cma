use cma_api_tools::{classify_frame, document_request_body_limit, Frame};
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
}
