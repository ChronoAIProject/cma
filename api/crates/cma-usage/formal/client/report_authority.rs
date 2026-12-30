use cma_usage::report_authority_rules::*;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

fn check_receipt_owner(retained: &str, current: &str) {
    let result = receipt_owner_matches(retained, Some(Some(current)));
    assert(result <==> retained.spec_bytes() == current.spec_bytes());
    let retired = receipt_owner_matches("owner", None);
    let malformed = receipt_owner_matches("owner", Some(None));
    assert(retired && !malformed); // checks receipt_owner_rule as report_authority_receipt_owner with check_receipt_owner in report_authority::receipt_requires_exact_live_owner
    let same = receipt_owner_matches("owner", Some(Some("owner")));
    assert(same);
}

fn check_job_identity(expected: &str, stored: &str) {
    let same = on_demand_identity(true, expected, false, Some(stored), Some(false), false);
    assert(same <==> expected.spec_bytes() == stored.spec_bytes());
    let ordinary = on_demand_identity(true, "owner", false, Some("owner"), Some(false), false);
    let retained = on_demand_identity(true, "owner", false, Some("owner"), Some(false), true);
    assert(ordinary && !retained); // checks on_demand_identity_rule as report_authority_identity with check_job_identity in report_authority::on_demand_requires_matching_ordinary_identity
    let other_query = on_demand_identity(false, "owner", false, Some("owner"), Some(false), false);
    let other_authority = on_demand_identity(true, "owner", false, Some("owner"), Some(true), false);
    assert(!other_query && !other_authority);
}

fn check_job_decision(expires: u64, at: u64) {
    let requested = on_demand_job(true, expires, at, JobStatus::Pending, true);
    assert((requested is Reuse) <==> expires > at);
    let observed = on_demand_job(true, 91, 90, JobStatus::Failed, false);
    assert(observed is Unavailable); // checks on_demand_job_rule as report_authority_job with check_job_decision in report_authority::on_demand_job_preserves_pending_and_expiry_order
    let replaced = on_demand_job(true, 91, 90, JobStatus::Failed, true);
    let expired = on_demand_job(true, 90, 90, JobStatus::Failed, false);
    let foreign = on_demand_job(false, 89, 90, JobStatus::Ready, true);
    assert(replaced is Start && expired is Start && foreign is Unavailable);
}

fn check_view_completion(expires: u64, ttl: u64) {
    let ready = on_demand_view(JobStatus::Ready, expires, ttl, 40, 10);
    assert(ready.is_none() <==> expires < ttl);
    assert(ready matches Some(view) ==> view.generated_at is Some
        && view.generated_at->Some_0 as int + ttl as int == expires as int);
    let exact = on_demand_view(JobStatus::Ready, 100, 60, 50, 10);
    assert(exact matches Some(view) && view.generated_at == Some(40) && view.stale && view.retry_after_seconds == 0); // checks on_demand_view_rule as report_authority_view with check_view_completion in report_authority::on_demand_view_uses_completion_time_and_exact_staleness
    let pending = on_demand_view(JobStatus::Pending, 1, 60, 50, 10);
    let failed = on_demand_view(JobStatus::Failed, 100, 60, 50, 10);
    assert(pending matches Some(view) && view.generated_at.is_none() && !view.stale && view.retry_after_seconds == 2);
    assert(failed.is_none());
}

}
