use cma_usage::budget::{Closure, ClosureReason, OperatorAdmissionState, PlatformAdmissionState};
use cma_usage::budget_spend_ledger_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_cloud_observation_input_rule(observed_through: u64, now: u64, units: u64) {
    let actual = cloud_observation_input(observed_through, now, units);
    let limit = cloud_observation_input(100, 100, 9_007_199_254_740_991);
    let too_large = cloud_observation_input(100, 100, 9_007_199_254_740_992);
    let future = cloud_observation_input(101, 100, 0);
    assert(limit && !too_large && !future && actual == (observed_through <= now && units <= 9_007_199_254_740_991)); // checks cloud_observation_input_rule as cloud_observation_input with budget_spend_ledger_rules::check_cloud_observation_input_rule in budget_spend_ledger_boundary::cloud_input_preserves_safe_units_and_the_period_endpoints
}

pub fn check_cloud_observation_period_rule(observed_through: u64, start: u64, end: u64) {
    let actual = cloud_observation_period(observed_through, start, end);
    let at_start = cloud_observation_period(100, 100, 200);
    let at_end = cloud_observation_period(200, 100, 200);
    let before = cloud_observation_period(99, 100, 200);
    let after = cloud_observation_period(201, 100, 200);
    assert(at_start && at_end && !before && !after && actual == (start <= observed_through <= end)); // checks cloud_observation_period_rule as cloud_observation_period with budget_spend_ledger_rules::check_cloud_observation_period_rule in budget_spend_ledger_boundary::cloud_input_preserves_safe_units_and_the_period_endpoints
}

pub fn check_cloud_observation_write_rule(retained_units: Option<u64>, proposed_units: u64) {
    let actual = cloud_observation_write(retained_units, proposed_units);
    let absent = cloud_observation_write(None, 0);
    let same = cloud_observation_write(Some(97), 97);
    let different = cloud_observation_write(Some(97), 96);
    assert(absent is Insert && same is Replay && different is Conflict && // checks cloud_observation_write_rule as cloud_observation_write with budget_spend_ledger_rules::check_cloud_observation_write_rule in budget_spend_ledger_boundary::cloud_replay_uses_exact_units_and_keeps_the_period_in_the_key
        ((actual is Insert) == retained_units.is_none()) &&
        ((actual is Replay) == (retained_units == Some(proposed_units))) &&
        ((actual is Conflict) == (retained_units matches Some(retained) && retained != proposed_units)));
}

pub fn check_budget_spend_policy_rule<P>(read: Option<(Option<P>, u64)>) {
    let actual = budget_spend_policy(read);
    let missing = budget_spend_policy::<u8>(None);
    let disabled = budget_spend_policy::<u8>(Some((None, 18)));
    let enabled = budget_spend_policy(Some((Some(7u8), 13)));
    assert(missing == (None, 0) && disabled == (None, 18) && enabled == (Some(7u8), 13) // checks budget_spend_policy_rule as budget_spend_policy with budget_spend_ledger_rules::check_budget_spend_policy_rule in budget_spend_ledger_boundary::settings_and_spend_results_keep_defaults_and_original_fields
        && (read.is_some() ==> actual == read.unwrap()) && (read.is_none() ==> actual == (None, 0)));
}

pub fn check_budget_spend_admission_state_rule() {
    let mut closures = Vec::new();
    closures.push(Closure {
        reason: ClosureReason::SpendStop,
        since: 79,
        settings_revision: 31,
        committed_at_entry: 700,
    });
    let configured = PlatformAdmissionState {
        configured: true,
        closures,
        operator_control: OperatorAdmissionState::Open,
    };
    let metered = budget_spend_admission_state(Some(configured), OperatorAdmissionState::Unreadable);
    let unmetered = budget_spend_admission_state(None, OperatorAdmissionState::Unreadable);
    assert(metered.configured && metered.closures@.len() == 1 // checks budget_spend_admission_state_rule as budget_spend_admission_state with budget_spend_ledger_rules::check_budget_spend_admission_state_rule in budget_spend_ledger_boundary::settings_and_spend_results_keep_defaults_and_original_fields
        && (metered.closures@[0].reason is SpendStop) && metered.closures@[0].committed_at_entry == 700
        && (metered.operator_control is Unreadable) && !unmetered.configured
        && unmetered.closures@.len() == 0 && (unmetered.operator_control is Unreadable));
}

pub fn check_budget_spend_read_state_rule(revision: u64, total: u64) {
    let on = budget_spend_read_state(revision, Some(BudgetSpendEvidence {
        levels: None, committed: Some(total), ledger: None,
    }));
    let off = budget_spend_read_state(19, None);
    assert(on.settings_revision == revision && on.metering_enabled && on.committed == Some(total) // checks budget_spend_read_state_rule as budget_spend_read_state with budget_spend_ledger_rules::check_budget_spend_read_state_rule in budget_spend_ledger_boundary::settings_and_spend_results_keep_defaults_and_original_fields
        && on.levels.is_none() && on.ledger.is_none() && off.settings_revision == 19
        && !off.metering_enabled && off.committed.is_none()
        && off.levels.is_none() && off.ledger.is_none());
}

pub fn check_cloud_observation_record_rule(through: u64, units: u64, now: u64, revision: u64) {
    let record = cloud_observation_record(through, units, now, revision);
    let sample = cloud_observation_record(71, 98, 103, 13);
    assert(record.observed_through == through && record.units == units // checks cloud_observation_record_rule as cloud_observation_record with budget_spend_ledger_rules::check_cloud_observation_record_rule in budget_spend_ledger_boundary::cloud_payload_keeps_both_times_units_and_the_settings_revision
        && record.recorded_at == now && record.settings_revision == revision
        && sample.observed_through == 71 && sample.units == 98
        && sample.recorded_at == 103 && sample.settings_revision == 13);
}

pub fn check_budget_spend_settings_decode_rule() {
    let missing = budget_spend_settings_decode::<u8, u8>(None);
    let present = budget_spend_settings_decode::<u8, u8>(Some(Ok(7)));
    let invalid = budget_spend_settings_decode::<u8, u8>(Some(Err(19)));
    assert(missing == Ok(None) && present == Ok(Some(7u8)) && invalid == Err(19u8)); // checks budget_spend_settings_decode_rule as budget_spend_settings_decode with budget_spend_ledger_rules::check_budget_spend_settings_decode_rule in budget_spend_ledger_boundary::settings_and_spend_results_keep_defaults_and_original_fields
}

pub fn check_cloud_observation_key_rule(start: &str, observed: &str) {
    let general = cloud_observation_key(start, observed);
    let first = cloud_observation_key("a", "b");
    let second = cloud_observation_key("b", "b");
    proof {
        reveal_strlit("observation:cloud:");
        reveal_strlit("a");
        reveal_strlit("b");
    }
    assert((general@ =~= "observation:cloud:"@ + start@ + seq![':'] + observed@) // checks cloud_observation_key_rule as cloud_observation_key with budget_spend_ledger_rules::check_cloud_observation_key_rule in budget_spend_ledger_boundary::cloud_replay_uses_exact_units_and_keeps_the_period_in_the_key
        && first@[18] == 'a' && second@[18] == 'b');
}

pub fn check_budget_spend_settings_fields_rule() {
    let enabled = budget_spend_settings_fields(Some(7u8), 31, true, Err::<u8, u8>(9));
    let disabled = budget_spend_settings_fields::<u8, _, _>(None, 19, false, Ok::<u8, u8>(8));
    assert(enabled.platform == Some(7u8) && enabled.revision == 31 // checks budget_spend_settings_fields_rule as budget_spend_settings_fields with budget_spend_ledger_rules::check_budget_spend_settings_fields_rule in budget_spend_ledger_boundary::settings_and_spend_results_keep_defaults_and_original_fields
        && enabled.operator_control && enabled.ceilings == Err(9u8)
        && disabled.platform.is_none() && disabled.revision == 19
        && !disabled.operator_control && disabled.ceilings == Ok(8u8));
}

pub fn check_budget_spend_admission_settings_rule() {
    let absent = budget_spend_admission_settings::<u8, _>(None, Ok::<u8, u8>(13));
    let disabled = budget_spend_admission_settings(
        Some(budget_spend_settings_fields::<u8, _, _>(
            None, 8, OperatorAdmissionState::Unreadable, Err::<u8, u8>(3),
        )),
        Ok(13),
    );
    let enabled = budget_spend_admission_settings(
        Some(budget_spend_settings_fields(Some(4u8), 19, OperatorAdmissionState::Open, Ok(2u8))),
        Err(6u8),
    );
    assert(absent.platform.is_none() && absent.revision == 0 && absent.operator_control is Open // checks budget_spend_admission_settings_rule as budget_spend_admission_settings with budget_spend_ledger_rules::check_budget_spend_admission_settings_rule in budget_spend_ledger_boundary::missing_and_disabled_admission_keep_their_original_controls
        && absent.ceilings == Ok(13u8) && disabled.platform.is_none() && disabled.revision == 8
        && disabled.operator_control is Unreadable && disabled.ceilings == Err(3u8)
        && enabled.platform == Some(4u8) && enabled.revision == 19 && enabled.ceilings == Ok(2u8));
}

pub fn check_cloud_observation_counter_fence_rule() {
    let counter = 0u8;
    let required = cloud_observation_counter_fence(Some(&counter));
    let skipped = cloud_observation_counter_fence::<u8>(None);
    assert(required && !skipped); // checks cloud_observation_counter_fence_rule as cloud_observation_counter_fence with budget_spend_ledger_rules::check_cloud_observation_counter_fence_rule in budget_spend_ledger_boundary::cloud_fence_uses_actual_counter_layout_presence
}

}
