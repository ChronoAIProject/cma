use cma_usage::{report_row_purge_at, report_row_status, RowLifecycleStatus};
use vstd::prelude::*;

verus! {

fn check_report_row_status() {
    let unavailable = report_row_status(None, RowLifecycleStatus::Unavailable, "running");
    assert(unavailable@ == "unavailable"@); // checks report_row_status_rule as export_report_row_status with check_report_row_status in report_row::report_row_persistence_and_sort_precedence
    let parked = report_row_status(None, RowLifecycleStatus::Authoritative { parked: true, status: Some("sleeping") }, "running");
    assert(parked@ == "failed"@);
    let supplied = report_row_status(Some(""), RowLifecycleStatus::Unavailable, "running");
    let fallback = report_row_status(None, RowLifecycleStatus::Authoritative { parked: false, status: None }, "running");
    assert(supplied@ == ""@ && fallback@ == "running"@);
}

fn check_report_row_purge_at() {
    let expiry = report_row_purge_at(300);
    assert(expiry == Some(360_000)); // checks report_row_purge_at_rule as export_report_row_purge_at with check_report_row_purge_at in report_row::report_row_persistence_and_sort_precedence
    let overflow = report_row_purge_at(u64::MAX);
    assert(overflow.is_none());
}

}
