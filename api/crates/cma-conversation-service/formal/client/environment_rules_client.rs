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

pub fn writable_requires_the_original_available_home_and_permission() {
    let available = EnvironmentHome::Record(MountedHome::Available);
    let unavailable = EnvironmentHome::Record(MountedHome::Unavailable);
    let missing = environment_writable(available, None);
    let denied = environment_writable(available, Some(false));
    let granted = environment_writable(available, Some(true));
    let no_home = environment_writable(unavailable, Some(true));
    assert(missing is None && denied == Some(false) && granted == Some(true) && no_home == Some(false)); // checks environment_writable_rule with environment_rules_client::writable_requires_the_original_available_home_and_permission in environment_rules::writable_requires_the_original_available_home_and_permission
}

}
