use cma_core_store::agent_commands::targeted_control_fences::rules::{
    earliest_floor, next_response_fence, output_fence, resource_order, ResourceFence,
    ResponseFenceField, RevisionMode,
};
use vstd::prelude::*;

verus! {
    pub fn check_floor(text: Option<u64>, presentation: Option<u64>) {
        let first = earliest_floor(Some(7), Some(9));
        let second = earliest_floor(Some(9), Some(7));
        let absent = earliest_floor(None, None);
        assert(first == Some(7u64) && second == Some(7u64) && absent.is_none()); // checks targeted_floor_rule with targeted_control_fences_client::check_floor in targeted_control_fences::observed_floor_is_the_earliest_retained_evidence
        if let Some(minimum) = earliest_floor(text, presentation) {
            assert(text == Some(minimum) || presentation == Some(minimum));
            assert((text.is_none() || minimum <= text.unwrap())
                && (presentation.is_none() || minimum <= presentation.unwrap()));
        }
    }

    pub fn check_output(mode: RevisionMode, text: Option<u64>, presentation: Option<u64>, observed: u64, current: u64) {
        let paired = output_fence(RevisionMode::PairedInterrupt, Some(7), Some(9), 7, 11);
        let at_current = output_fence(RevisionMode::PublicCancel, Some(7), Some(9), 11, 11);
        assert(paired.fresh_floor == Some(9u64) && paired.observed_advance && paired.has_presentation && !at_current.observed_advance); // checks targeted_output_fence_rule with targeted_control_fences_client::check_output in targeted_control_fences::paired_interrupt_keeps_its_presentation_floor_and_current_is_excluded
        let result = output_fence(mode, text, presentation, observed, current);
        if result.observed_advance {
            assert(observed < current);
            assert((text.is_some() && text.unwrap() <= observed)
                || (presentation.is_some() && presentation.unwrap() <= observed));
        }
    }

    pub fn check_response_fence(field: ResponseFenceField) {
        let missing = next_response_fence(ResponseFenceField::Absent);
        let positive = next_response_fence(ResponseFenceField::Integer(7));
        let zero = next_response_fence(ResponseFenceField::Integer(0));
        let saturated = next_response_fence(ResponseFenceField::Integer(i64::MAX));
        let malformed = next_response_fence(ResponseFenceField::Invalid);
        assert(missing == Some(1u64) && positive == Some(8u64) && zero.is_none() && saturated.is_none() && malformed.is_none()); // checks targeted_response_fence_rule with targeted_control_fences_client::check_response_fence in targeted_control_fences::response_fence_requires_positive_int64_and_refuses_overflow
        if let Some(next) = next_response_fence(field) {
            assert(1 <= next <= i64::MAX as u64);
        }
    }

    pub fn check_order(agent: u64, sandbox: u64) {
        let choices = resource_order(agent, sandbox);
        let literal = resource_order(17u64, 31u64);
        assert(choices@[0] == ResourceFence::Agent(agent) && choices@[1] == ResourceFence::Sandbox(sandbox) && literal@[0] == ResourceFence::Agent(17u64) && literal@[1] == ResourceFence::Sandbox(31u64)); // checks targeted_write_order_rule with targeted_control_fences_client::check_order in targeted_control_fences::resource_plan_keeps_exact_agent_before_exact_parent
    }
}
