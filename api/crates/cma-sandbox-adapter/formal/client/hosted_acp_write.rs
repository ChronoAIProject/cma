use cma_sandbox_adapter::hosted_acp_write_policy::{
    acp_write_route, first_acp_retirement, legacy_acp_frame_capacity, retired_acp_prompt,
    AcpWriteRoute, RetiredAcpWrite,
};
use vstd::prelude::*;

verus! {

pub fn check_acp_write_route(retired: bool, admitted: Option<&u32>) {
    let actual = acp_write_route(retired, admitted);
    let retired_with_storage = acp_write_route(true, Some(&10u32));
    let admitted_live = acp_write_route(false, Some(&10u32));
    let legacy_live = acp_write_route(false, None::<&u32>);
    assert(((actual is Retired) == retired) // checks acp_write_route_rule with hosted_acp_write::check_acp_write_route in hosted_acp_write::write_and_retirement_follow_the_original_observations
        && ((actual is Admitted) == (!retired && admitted is Some))
        && ((actual is Legacy) == (!retired && admitted is None))
        && retired_with_storage is Retired && admitted_live is Admitted && legacy_live is Legacy);
}

pub fn check_legacy_frame_capacity(length: usize) {
    let actual = legacy_acp_frame_capacity(length);
    let limit = legacy_acp_frame_capacity(4_194_304);
    let excess = legacy_acp_frame_capacity(4_194_305);
    let empty = legacy_acp_frame_capacity(0);
    assert((match actual { Some(bytes) => length <= 4_194_304 && bytes as int == length as int + 1, // checks legacy_acp_frame_capacity_rule with hosted_acp_write::check_legacy_frame_capacity in hosted_acp_write::legacy_acp_write_keeps_exact_lane_payload_and_limit
        None => length > 4_194_304 }) && limit == Some(4_194_305) && excess is None && empty == Some(1));
}

pub fn check_first_acp_retirement(previously_retired: bool) {
    let actual = first_acp_retirement(previously_retired);
    let first = first_acp_retirement(false);
    let repeat = first_acp_retirement(true);
    assert(actual == !previously_retired && first && !repeat); // checks first_acp_retirement_rule with hosted_acp_write::check_first_acp_retirement in hosted_acp_write::write_and_retirement_follow_the_original_observations
}

pub fn check_retired_acp_prompt(prompt: bool) {
    let actual = retired_acp_prompt(prompt);
    let prompt_refusal = retired_acp_prompt(true);
    let control_refusal = retired_acp_prompt(false);
    assert(((actual is PromptNotWritten) == prompt) // checks retired_acp_prompt_rule with hosted_acp_write::check_retired_acp_prompt in hosted_acp_write::write_and_retirement_follow_the_original_observations
        && prompt_refusal is PromptNotWritten && control_refusal is Unavailable);
}

}
