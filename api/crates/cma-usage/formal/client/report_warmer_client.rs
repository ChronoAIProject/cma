use cma_usage::report_warmer_rules::*;
use vstd::prelude::*;

verus! {

pub fn both_switches_are_required_before_the_original_timing_and_seed() {
    let idle = warm_schedule(false, true, 300);
    let off = warm_schedule(true, false, 300);
    let live = warm_schedule(true, true, 300);
    assert(idle.is_none() && off.is_none() && (live matches Some(schedule) // checks warm_schedule_rule as warm_schedule with report_warmer_client::both_switches_are_required_before_the_original_timing_and_seed in report_warmer_boundary::warmer_keeps_both_config_switches_and_original_control_lease
        && schedule.interval_seconds == 300 && schedule.deadline_seconds == 45
        && schedule.lease_seconds == 70 && schedule.key@ == "view-warmer"@
        && schedule.schema_version == 1 && schedule.initial_expiry == 0
        && schedule.initial_holder@ == ""@ && schedule.holder_prefix@ == "usage-warmer-"@));
}

pub fn configured_admin_still_requires_non_admin_canary_authorization() {
    let canary = warm_scope_plan("configured-owner", true, Some("test-sandbox"));
    let entire = warm_scope_plan("configured-owner", true, None);
    assert(canary.admin && canary.requested_id == Some("test-sandbox") && (canary.canary matches Some(check) // checks warm_scope_plan_rule as warm_scope_plan with report_warmer_client::configured_admin_still_requires_non_admin_canary_authorization in report_warmer_boundary::warmer_requires_configured_owner_for_the_exact_named_canary
        && !check.admin && check.principal@ == "configured-owner"@ && check.sandbox_id@ == "test-sandbox"@)
        && entire.admin && entire.requested_id.is_none() && entire.canary.is_none());
}

pub fn log_success_requires_completion_and_an_accepted_attempt() {
    let complete = warm_success::<u8, u8>(Ok(Ok(())));
    let failure = warm_success::<u8, u8>(Ok(Err(1)));
    let timeout = warm_success::<u8, u8>(Err(1));
    assert(complete && !failure && !timeout); // checks warm_success_rule as warm_success with report_warmer_client::log_success_requires_completion_and_an_accepted_attempt in report_warmer_boundary::warmer_log_distinguishes_refusal_and_timeout_from_success
}

}
