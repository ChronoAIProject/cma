use cma_core_store::targeted_control_fence::rules::{
    earliest_floor, next_response_fence, output_fence, resource_order, ResourceFence,
    ResponseFenceField, RevisionMode,
};
use vstd::prelude::*;

verus! {
    fn check_floor(text: Option<u64>, presentation: Option<u64>) {
        let distinct = earliest_floor(Some(7), Some(9));
        assert(distinct == Some(7u64)); // checks targeted_floor_rule with targeted_control_fence_client::check_floor in targeted_control_fence::observed_floor_is_the_earliest_retained_evidence
        let absent = earliest_floor(None, None);
        assert(absent.is_none());
        if let Some(minimum) = earliest_floor(text, presentation) {
            assert(text == Some(minimum) || presentation == Some(minimum));
            assert((text.is_none() || minimum <= text.unwrap())
                && (presentation.is_none() || minimum <= presentation.unwrap()));
        }
    }

    fn check_output(
        mode: RevisionMode, text: Option<u64>, presentation: Option<u64>, observed: u64, current: u64,
    ) {
        let paired = output_fence(RevisionMode::PairedInterrupt, Some(7), Some(9), 7, 11);
        assert(paired.fresh_floor == Some(9u64)); // checks targeted_output_fence_rule with targeted_control_fence_client::check_output in targeted_control_fence::paired_interrupt_keeps_its_presentation_floor_and_current_is_excluded
        assert(paired.observed_advance && paired.has_presentation);
        let at_current = output_fence(RevisionMode::PublicCancel, Some(7), Some(9), 11, 11);
        assert(!at_current.observed_advance);
        let result = output_fence(mode, text, presentation, observed, current);
        if result.observed_advance {
            assert(observed < current);
            assert((text.is_some() && text.unwrap() <= observed)
                || (presentation.is_some() && presentation.unwrap() <= observed));
        }
    }

    fn check_response_fence(field: ResponseFenceField) {
        let zero = next_response_fence(ResponseFenceField::Integer(0));
        assert(zero.is_none()); // checks targeted_response_fence_rule with targeted_control_fence_client::check_response_fence in targeted_control_fence::response_fence_requires_positive_int64_and_refuses_overflow
        let missing = next_response_fence(ResponseFenceField::Absent);
        assert(missing == Some(1u64));
        let result = next_response_fence(field);
        if let Some(next) = result {
            assert(1 <= next <= i64::MAX as u64);
        }
    }

    fn check_order() {
        let (first, second) = resource_order();
        assert(first == ResourceFence::Agent && second == ResourceFence::Sandbox); // checks targeted_write_order_rule with targeted_control_fence_client::check_order in targeted_control_fence::resource_writes_run_agent_before_sandbox_and_stop_on_refusal
    }
}
