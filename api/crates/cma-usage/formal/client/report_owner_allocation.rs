use cma_usage::{owner_allocation_access, owner_allocation_coverage, owner_allocation_identity, owner_allocation_window};
use cma_usage::sandbox_metrics::MetricsError;
use vstd::prelude::*;

verus! {

fn check_owner_allocation_access() {
    let tenant = owner_allocation_access(false);
    assert(tenant matches Err(MetricsError::Forbidden)); // checks owner_allocation_access_rule as export_owner_allocation_access with check_owner_allocation_access in report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
    let admin = owner_allocation_access(true);
    assert(admin is Ok);
}

fn check_owner_allocation_coverage() {
    let exact = owner_allocation_coverage(3, Some(3));
    let missing_member = owner_allocation_coverage(2, Some(3));
    assert(!missing_member); // checks owner_allocation_coverage_rule as export_owner_allocation_coverage with check_owner_allocation_coverage in report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
    let no_total = owner_allocation_coverage(0, None);
    let negative = owner_allocation_coverage(-1, Some(u64::MAX));
    assert(exact && !no_total && !negative);
}

fn check_owner_allocation_window() {
    let first = owner_allocation_window(4, None, 2);
    assert(first == Some((0, 3))); // checks owner_allocation_window_rule as export_owner_allocation_window with check_owner_allocation_window in report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
    let final_page = owner_allocation_window(4, Some(2), 2);
    let exhausted = owner_allocation_window(4, Some(3), 2);
    let invalid = owner_allocation_window(4, Some(4), 2);
    assert(final_page == Some((3, 4)) && exhausted == Some((4, 4)) && invalid.is_none());
}

fn check_owner_allocation_identity() {
    proof { reveal_strlit(""); reveal_strlit("a"); }
    let changed_source = owner_allocation_identity("a", Some("a"), Some(""), Some(0), 0);
    assert(!changed_source); // checks owner_allocation_identity_rule as export_owner_allocation_identity with check_owner_allocation_identity in report_owner_allocation::committed_owner_page_checks_access_coverage_and_lookahead
    let exact = owner_allocation_identity("a", Some("a"), Some("a"), Some(0), 0);
    let wrong_rank = owner_allocation_identity("a", Some("a"), Some("a"), Some(1), 0);
    assert(exact && !wrong_rank);
}

}
