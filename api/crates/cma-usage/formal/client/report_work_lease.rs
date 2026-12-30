use cma_usage::{report_pressure_created_at, report_pressure_retry, report_work_deadline, report_work_state};
use vstd::prelude::*;

verus! {

fn check_report_work_state() {
    let retained = report_work_state(true);
    assert(retained@ == "view_running"@); // checks report_work_state_rule as export_report_work_state with check_report_work_state in report_work_lease::report_work_lease_preserves_exact_claim_and_deferral
    let ordinary = report_work_state(false);
    assert(ordinary@ == "running"@);
}

fn check_report_pressure_retry() {
    let first = report_pressure_retry(1);
    assert(first matches Some(retry) && retry.wait_seconds == 5); // checks report_pressure_retry_rule as export_report_pressure_retry with check_report_pressure_retry in report_work_lease::report_work_lease_preserves_exact_claim_and_deferral
    assert(first matches Some(retry) && retry.started_within == 30 && retry.minimum_remaining == 70);
    let second = report_pressure_retry(2);
    assert(second.is_none());
}

fn check_report_pressure_created_at() {
    let recent = report_pressure_created_at(41, 30);
    assert(recent == 11); // checks report_pressure_created_at_rule as export_report_pressure_created_at with check_report_pressure_created_at in report_work_lease::report_work_lease_preserves_exact_claim_and_deferral
    let early = report_pressure_created_at(29, 30);
    assert(early == 0);
}

fn check_report_work_deadline() {
    let later = report_work_deadline(41, 70);
    assert(later == Some(111)); // checks report_work_deadline_rule as export_report_work_deadline with check_report_work_deadline in report_work_lease::report_work_lease_preserves_exact_claim_and_deferral
    let overflow = report_work_deadline(u64::MAX - 69, 70);
    assert(overflow.is_none());
}

}
