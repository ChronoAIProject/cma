use cma_usage::{sandbox_usage::SandboxUsage, usage_save_custody_rules::*};
use vstd::prelude::*;

verus! {

pub fn only_protocol_acquisition_retains_the_original_floor_and_filter() {
    let predicate = 17_u64;
    let acquired = usage_save_custody(Some(&predicate), true);
    let older = usage_save_custody(Some(&predicate), false);
    let replacement = usage_save_custody::<u64>(None, true);
    assert(acquired.retain_authority_floor && !older.retain_authority_floor // checks usage_save_custody_rule as usage_save_custody with usage_save_custody_client::only_protocol_acquisition_retains_the_original_floor_and_filter in usage_save_custody_boundary::save_custody_keeps_the_actual_filter_and_authority_flag
        && !replacement.retain_authority_floor && replacement.write is Replacement
        && (acquired.write matches UsageSaveWrite::Acquisition(filter) && *filter == 17)
        && (older.write matches UsageSaveWrite::Acquisition(filter) && *filter == 17));
}

pub fn either_original_runtime_image_field_requires_the_fence() {
    let equal = usage_save_image_fence(Some(2), Some(2), Some("old"), Some("old"));
    let only_origin = usage_save_image_fence(Some(2), None, Some("old"), Some("old"));
    let only_trigger = usage_save_image_fence(Some(2), Some(2), Some("old"), Some("new"));
    let missing = usage_save_image_fence(None, None, None, Some("new"));
    assert(!equal && only_origin && only_trigger && missing); // checks usage_save_image_fence_rule as usage_save_image_fence with usage_save_custody_client::either_original_runtime_image_field_requires_the_fence in usage_save_custody_boundary::save_fences_each_original_image_field
}

pub fn a_revision_only_mismatch_rebaselines_before_reading_the_mode(previous: &SandboxUsage)
    requires previous.source_seq == 15, previous.source_revision == 7,
{
    let revision = usage_source_dispatch(Some(previous), (15, 8));
    let sequence = usage_source_dispatch(Some(previous), (16, 7));
    let matching = usage_source_dispatch(Some(previous), (15, 7));
    let empty = usage_source_dispatch(None, (15, 7));
    assert((revision matches UsageSourceDispatch::Rebaseline(prior) && prior == previous) // checks usage_source_dispatch_rule as usage_source_dispatch with usage_save_custody_client::a_revision_only_mismatch_rebaselines_before_reading_the_mode in usage_save_custody_boundary::source_dispatch_keeps_the_original_retained_state
        && (sequence matches UsageSourceDispatch::Rebaseline(prior) && prior == previous)
        && (matching matches UsageSourceDispatch::ReadMode(prior) && prior == Some(previous))
        && (empty matches UsageSourceDispatch::ReadMode(None)));
}

}
