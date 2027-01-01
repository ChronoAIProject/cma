use cma_conversation_service::environment_rules::*;
use vstd::prelude::*;

verus! {


pub fn mounted_home_requires_view_permission_before_active_state() {
    let forbidden = environment_home(false, false, Some(MountedHome::Available));
    let inactive = environment_home(true, false, Some(MountedHome::Available));
    let read = environment_home(true, true, None);
    let unsupported = environment_home(true, true, Some(MountedHome::Unsupported));
    assert(forbidden == EnvironmentHome::Forbidden && inactive == EnvironmentHome::Inactive && read == EnvironmentHome::CheckMount && unsupported == EnvironmentHome::Record(MountedHome::Unsupported)); // checks environment_home_rule with mounted_home_requires_view_permission_before_active_state in environment_rules::mounted_home_requires_view_permission_before_active_state
}

pub fn background_probe_requires_all_three_original_facts() {
    let wanted = environment_background(true, true, true);
    let no_adapter = environment_background(false, true, true);
    let no_history = environment_background(true, false, true);
    let inactive = environment_background(true, true, false);
    assert(wanted && !no_adapter && !no_history && !inactive); // checks environment_background_rule with background_probe_requires_all_three_original_facts in environment_rules::background_probe_requires_all_three_original_facts
}

pub fn an_observed_entry_wins_and_only_the_winning_claim_uses_capacity() {
    let settled = environment_observation(true, Some(true), Some(true));
    let unclaimed = environment_observation(false, None, None);
    let lost = environment_observation(false, Some(false), Some(true));
    let capacity = environment_observation(false, Some(true), None);
    let release = environment_observation(false, Some(true), Some(false));
    let start = environment_observation(false, Some(true), Some(true));
    assert(settled == CacheObservation::Retain && unclaimed == CacheObservation::Claim && lost == CacheObservation::Retain && capacity == CacheObservation::ReadCapacity && release == CacheObservation::Release && start == CacheObservation::Start); // checks environment_observation_rule with an_observed_entry_wins_and_only_the_winning_claim_uses_capacity in environment_rules::an_observed_entry_wins_and_only_the_winning_claim_uses_capacity
}

pub fn every_part_of_the_authorized_snapshot_remains_current() {
    let exact = environment_snapshot(true, true, true, true, true);
    let runtime = environment_snapshot(false, true, true, true, true);
    let home = environment_snapshot(true, false, true, true, true);
    let status = environment_snapshot(true, true, false, true, true);
    let credential = environment_snapshot(true, true, true, false, true);
    let agent = environment_snapshot(true, true, true, true, false);
    assert(exact && !runtime && !home && !status && !credential && !agent); // checks environment_snapshot_rule with every_part_of_the_authorized_snapshot_remains_current in environment_rules::every_part_of_the_authorized_snapshot_remains_current
}

pub fn either_temporary_feature_requests_revalidation() {
    let browser = environment_retry(true, false);
    let control = environment_retry(false, true);
    let settled = environment_retry(false, false);
    assert(browser && control && !settled); // checks environment_retry_rule with either_temporary_feature_requests_revalidation in environment_rules::either_temporary_feature_requests_revalidation
}

pub fn retry_delay_keeps_the_digest_byte_remainder() {
    let minimum = environment_retry_delay(0);
    let middle = environment_retry_delay(4);
    let maximum = environment_retry_delay(5);
    let last = environment_retry_delay(255);
    assert(minimum == 2 && middle == 3 && maximum == 4 && last == 2); // checks environment_retry_delay_rule with retry_delay_keeps_the_digest_byte_remainder in environment_rules::retry_delay_keeps_the_digest_byte_remainder
}

}
