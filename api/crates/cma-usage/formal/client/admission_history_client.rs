use cma_usage::admission_history_rules::*;
use vstd::prelude::*;

verus! {

pub fn retries_only_a_transient_start_and_reads_only_after_start() {
    let started = admission_history_start::<u64>(HistoryStartResult::Started);
    let transient = admission_history_start::<u64>(HistoryStartResult::Transient);
    let failed = admission_history_start(HistoryStartResult::Failed(73u64));
    assert(started is Read && transient is Retry && (failed matches HistoryStartPlan::Refuse(error) && error == 73)); // checks admission_history_start_rule as admission_history_start with admission_history_client::retries_only_a_transient_start_and_reads_only_after_start in admission_history_boundary::admission_history_only_retries_the_original_start_read_and_commit_outcomes
}

pub fn failed_reads_abort_and_only_census_failure_refreshes_readiness() {
    let complete = admission_history_read::<u64, u64, u64, u64>(HistoryReadResult::Complete(1));
    let census = admission_history_read::<u64, u64, u64, u64>(HistoryReadResult::CensusFailed(2));
    let transient = admission_history_read::<u64, u64, u64, u64>(HistoryReadResult::TransientDriver);
    let driver = admission_history_read::<u64, u64, u64, u64>(HistoryReadResult::DriverFailed(3));
    let invalid = admission_history_read::<u64, u64, u64, u64>(HistoryReadResult::InvalidRecord(4));
    assert((complete matches HistoryReadPlan::Commit(read) && read == 1) // checks admission_history_read_rule as admission_history_read with admission_history_client::failed_reads_abort_and_only_census_failure_refreshes_readiness in admission_history_boundary::admission_history_only_retries_the_original_start_read_and_commit_outcomes
        && (census matches HistoryReadPlan::AbortAndRefresh(error) && error == 2)
        && transient is AbortAndRetry
        && (driver matches HistoryReadPlan::AbortAndRefuseDriver(error) && error == 3)
        && (invalid matches HistoryReadPlan::AbortAndRefuseRecord(error) && error == 4));
}

pub fn a_failed_census_uses_refreshed_refusal_or_the_unavailable_status() {
    let ready = admission_history_census(Ok(()), 0);
    let already_unavailable = admission_history_census(Err(2), 0);
    assert(ready == 0 && already_unavailable == 2); // checks admission_history_census_rule as admission_history_census with admission_history_client::a_failed_census_uses_refreshed_refusal_or_the_unavailable_status in admission_history_boundary::admission_history_only_retries_the_original_start_read_and_commit_outcomes
}

pub fn only_an_acknowledged_verified_snapshot_reports_drift() {
    let verified = admission_history_commit::<u64, i64>(HistoryCommitResult::Acknowledged, Some(-3));
    let unverified = admission_history_commit::<u64, i64>(HistoryCommitResult::Acknowledged, None);
    let retry = admission_history_commit::<u64, i64>(HistoryCommitResult::Retry, Some(-3));
    let unknown = admission_history_commit(HistoryCommitResult::Unknown(81u64), Some(-3i64));
    let failed = admission_history_commit(HistoryCommitResult::Failed(82u64), Some(-3i64));
    assert((verified matches HistoryCommitPlan::ReportDriftAndReturn(sample) && sample == -3) // checks admission_history_commit_rule as admission_history_commit with admission_history_client::only_an_acknowledged_verified_snapshot_reports_drift in admission_history_boundary::admission_history_only_retries_the_original_start_read_and_commit_outcomes
        && unverified is Return && retry is Retry
        && (unknown matches HistoryCommitPlan::Refuse(error) && error == 81)
        && (failed matches HistoryCommitPlan::Refuse(error) && error == 82));
}

pub fn revision_keys_keep_twenty_digits_and_the_full_unsigned_revision() {
    proof {
        assert(history_decimal_digits(43, 20) == seq![48u8, 48, 48, 48, 48, 48, 48, 48, 48, 48,
            48, 48, 48, 48, 48, 48, 48, 48, 52, 51]) by (compute_only);
        assert(history_decimal_digits(18446744073709551615int, 20) == seq![49u8, 56, 52, 52, 54,
            55, 52, 52, 48, 55, 51, 55, 48, 57, 53, 53, 49, 54, 49, 53]) by (compute_only);
    }
    let small = admission_history_digits(43, 20);
    let maximum = admission_history_digits(u64::MAX, 20);
    assert(small@ == seq![48u8, 48, 48, 48, 48, 48, 48, 48, 48, 48, // checks admission_history_digits_rule as admission_history_digits with admission_history_client::revision_keys_keep_twenty_digits_and_the_full_unsigned_revision in admission_history_boundary::admission_history_revision_digits_keep_the_original_twenty_byte_format
        48, 48, 48, 48, 48, 48, 48, 48, 52, 51]
        && maximum@ == seq![49u8, 56, 52, 52, 54, 55, 52, 52, 48, 55,
            51, 55, 48, 57, 53, 53, 49, 54, 49, 53]);
}

}
