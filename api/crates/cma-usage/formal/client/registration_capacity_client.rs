use cma_usage::registration_capacity_rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn check_registration_commit() {
    let committed = registration_commit::<u64>(CommitResolution::Committed);
    let retry = registration_commit(CommitResolution::Retry(1u64));
    let unknown = registration_commit(CommitResolution::Unknown(2u64));
    let failed = registration_commit(CommitResolution::Failed(3u64));
    assert(unknown matches RegistrationCommit::Unknown(error) && error == 2); // checks registration_commit_rule as registration_commit with check_registration_commit in registration_capacity::unknown_commit_cannot_retry_or_return_success
    assert(committed is Return && retry is Retry);
    assert(failed matches RegistrationCommit::Failed(error) && error == 3);
}

fn check_registration_evidence_next() {
    let receipt = registration_evidence_next(true, 0);
    let first = registration_evidence_next(false, 0);
    let last = registration_evidence_next(false, 13);
    let exhausted = registration_evidence_next(false, 14);
    assert(receipt is Known); // checks registration_evidence_next_rule as registration_evidence_next with check_registration_evidence_next in registration_capacity::retained_registration_or_first_observation_stops_the_ordered_search
    assert(first matches RegistrationEvidence::Find {index} && index == 0);
    assert(last matches RegistrationEvidence::Find {index} && index == 13);
    assert(exhausted is Unknown);
}

fn check_registration_open() {
    let missing = registration_open(true, RegistrationMarker::Missing);
    let legacy = registration_open(false, RegistrationMarker::Missing);
    let valid = registration_open(true, RegistrationMarker::Readable);
    let corrupt = registration_open(true, RegistrationMarker::Unreadable);
    assert(corrupt matches RegistrationOpen::Open {activated, quarantine} && activated && quarantine); // checks registration_open_rule as registration_open with check_registration_open in registration_capacity::unreadable_activation_keeps_the_cohort_and_quarantines_writes
    assert(missing is MissingActivation);
    assert(legacy matches RegistrationOpen::Open {activated, quarantine} && !activated && !quarantine);
    assert(valid matches RegistrationOpen::Open {activated, quarantine} && activated && !quarantine);
}

fn check_registration_retained_count() {
    let bad_activation = registration_retained_count(Some(-1), Some(-1));
    let missing_count = registration_retained_count(Some(10), None);
    let actual = registration_retained_count(Some(0), Some(42));
    assert(bad_activation == Err(RegistrationCountError::Activation)); // checks registration_retained_count_rule as registration_retained_count with check_registration_retained_count in registration_capacity::registration_count_checks_activation_before_the_actual_count
    assert(missing_count == Err(RegistrationCountError::Count) && actual == Ok(42));
}

fn check_registration_upper_bound() {
    let absent = registration_upper_bound(None);
    let zero = registration_upper_bound(Some(0));
    let maximum = registration_upper_bound(Some(u32::MAX));
    assert(absent == i64::MAX); // checks registration_upper_bound_rule as registration_upper_bound with check_registration_upper_bound in registration_capacity::unset_public_ceiling_still_bounds_the_signed_counter
    assert(zero == 0 && maximum as int == u32::MAX as int);
}

fn check_registration_unactivated() {
    let legacy = registration_unactivated(None, false, false);
    let observed = registration_unactivated(None, false, true);
    let required = registration_unactivated(None, true, false);
    let limited = registration_unactivated(Some(0), false, false);
    assert(!observed); // checks registration_unactivated_rule as registration_unactivated with check_registration_unactivated in registration_capacity::legacy_can_admit_only_before_any_activation
    assert(legacy && !required && !limited);
}

fn check_registration_availability_read() {
    let unreadable = registration_availability_read(Err(()), false);
    let inactive = registration_availability_read(Ok(None), false);
    let required = registration_availability_read(Ok(None), true);
    let zero = registration_availability_read(Ok(Some(0)), false);
    assert(unreadable is Refuse); // checks registration_availability_read_rule as registration_availability_read with check_registration_availability_read in registration_capacity::availability_reads_only_when_settings_and_activation_require_it
    assert(inactive matches RegistrationAvailability::CheckObservation {upper} && upper == i64::MAX as u64);
    assert(required matches RegistrationAvailability::ReadCount {upper} && upper == i64::MAX as u64);
    assert(zero matches RegistrationAvailability::ReadCount {upper} && upper == 0);
}

fn check_registration_available_count() {
    let equal = registration_available_count(Ok(4), 4);
    let below = registration_available_count(Ok(3), 4);
    let invalid = registration_available_count(Err(RegistrationCountError::Count), 4);
    assert(!equal); // checks registration_available_count_rule as registration_available_count with check_registration_available_count in registration_capacity::availability_requires_a_readable_count_strictly_below_the_ceiling
    assert(!invalid && below);
}

fn check_registration_body_failure() {
    let unreadable = registration_body_failure::<u64>(RegistrationBodyFailure::Unreadable);
    let retry = registration_body_failure(RegistrationBodyFailure::Driver { error: 11u64, retry: true });
    let failed = registration_body_failure(RegistrationBodyFailure::Driver { error: 12u64, retry: false });
    assert(unreadable is Refuse); // checks registration_body_failure_rule as registration_body_failure with check_registration_body_failure in registration_capacity::unreadable_and_driver_body_failures_remain_distinct_after_abort
    assert(retry is Retry);
    assert(failed matches RegistrationBodyDisposition::Driver(error) && error == 12);
}

fn check_registration_activation_retry() {
    let unreadable = registration_activation_retry(None);
    let failure = registration_activation_retry(Some(false));
    let driver = registration_activation_retry(Some(true));
    assert(!unreadable); // checks registration_activation_retry_rule as registration_activation_retry with check_registration_activation_retry in registration_capacity::activation_retries_only_the_authorized_driver_failure
    assert(!failure && driver);
}

}
