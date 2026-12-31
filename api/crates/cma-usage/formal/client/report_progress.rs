use cma_usage::{binding_timestamp, progress_read, progress_should_decode, progress_write, sandbox_metrics::MetricsError};
use vstd::prelude::*;

verus! {

pub fn check_report_progress_read(value: u64, empty: u64) {
    let retained = progress_read(true, Some(Ok(value)), empty);
    assert(retained == Ok(value));
    let bad = progress_read(true, Some(Err::<u64, _>(MetricsError::Unavailable)), empty);
    assert(bad is Err && bad->Err_0 is Unavailable);
    let missing = progress_read(false, None, empty);
    assert(missing == Ok(empty)); // checks progress_read_rule as report_progress_read with report_progress::check_report_progress_read in report_progress_rules::tests::progress_record_and_lease_boundaries
    let first = progress_read(false, None, 0u64);
    assert(first == Ok(0));
    let inconsistent = progress_read(true, None, 0u64);
    assert(inconsistent == Err(MetricsError::Unavailable));
}

pub fn check_report_progress_decode() {
    let absent = progress_should_decode(false);
    assert(!absent); // checks progress_decode_rule as report_progress_decode with report_progress::check_report_progress_decode in report_progress_rules::tests::progress_record_and_lease_boundaries
    let present = progress_should_decode(true);
    assert(present);
}

pub fn check_report_progress_write(matched: u64) {
    let result = progress_write(matched);
    assert(result is Ok <==> matched == 1);
    let one = progress_write(1);
    assert(one is Ok);
    let two = progress_write(2);
    assert(two is Err && two->Err_0 is Unavailable); // checks progress_write_rule as report_progress_write with report_progress::check_report_progress_write in report_progress_rules::tests::progress_record_and_lease_boundaries
    let none = progress_write(0);
    assert(none is Err && none->Err_0 is Unavailable);
}

pub fn check_report_binding_timestamp(value: i64) {
    let result = binding_timestamp(value);
    assert(value >= 0 ==> result as int == value as int);
    assert(value < 0 ==> result as int - 18446744073709551616 == value as int); // checks binding_timestamp_rule as report_binding_timestamp with report_progress::check_report_binding_timestamp in report_progress_rules::tests::progress_record_and_lease_boundaries
    let one = binding_timestamp(1);
    assert(one == 1);
    let last = binding_timestamp(-1_i64);
    assert(last == u64::MAX);
}

}
