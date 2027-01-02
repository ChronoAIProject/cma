use cma_sandbox_domain::lease::{
    lease_facts,
    startup_custody::{custody_request, same_lease, same_start, start_is_live, startup_custody, CustodyRequest, StartupCustody},
    ActiveOpLease, MajorOpKind, OpExecPhase,
};
use vstd::prelude::*;

verus! {

spec fn renewed_lease(custody: StartupCustody) -> Option<ActiveOpLease> {
    match custody {
        StartupCustody::Renewed(lease) => Some(lease),
        _ => None,
    }
}

pub fn check_startup_custody(claimed: &ActiveOpLease, stored: &ActiveOpLease, other: &ActiveOpLease, now: i64, end: i64, deadline: i64)
    requires
        lease_facts(claimed).1 is StartAgent,
        lease_facts(claimed).7 is Executing,
        lease_facts(stored) == lease_facts(claimed),
        lease_facts(other).5 != lease_facts(claimed).5,
        now < i64::MAX - 5_000,
        now < lease_facts(claimed).6,
        now < lease_facts(claimed).5 <= now + 5_000,
        end == lease_facts(claimed).5,
        deadline == lease_facts(claimed).6,
{
    let absent = startup_custody(claimed, None, CustodyRequest::Recover, now);
    let read = startup_custody(claimed, Some(stored), CustodyRequest::Read, now);
    let recovered = startup_custody(claimed, Some(stored), CustodyRequest::Recover, now);
    let renewed = startup_custody(claimed, Some(stored), CustodyRequest::Renew(claimed), now);
    let stale = startup_custody(claimed, Some(stored), CustodyRequest::Renew(other), now);
    let late = startup_custody(claimed, Some(stored), CustodyRequest::Renew(claimed), deadline);
    let ended = startup_custody(claimed, Some(stored), CustodyRequest::Renew(claimed), end);
    let ghost lease = lease_facts(&renewed_lease(renewed)->Some_0);
    let ghost later = renewed is Renewed && lease.5 == now + 5_000 && lease.2 == lease_facts(claimed).2 && lease.3 == lease_facts(claimed).3;
    let ghost refused = absent is Refused && stale is Refused && ended is Refused;
    assert(refused && late is Refused && read is Held && recovered is Held && later); // checks startup_lease_rule with startup_custody_client::check_startup_custody in startup_custody::only_the_exact_incumbent_renews_a_live_start
}

pub fn check_custody_request(incumbent: &ActiveOpLease) {
    let renewal = custody_request(Some(incumbent), true);
    let recovery = custody_request(None, true);
    let read = custody_request(None, false);
    assert(renewal is Renew && recovery is Recover && read is Read); // checks custody_request_rule with startup_custody_client::check_custody_request in startup_custody::a_renewal_is_never_a_recovery
}

pub fn check_same_start(claimed: &ActiveOpLease, stored: &ActiveOpLease) {
    let same = same_start(claimed, stored);
    let ghost claim = lease_facts(claimed);
    let ghost row = lease_facts(stored);
    let ghost whole = claim.1 is StartAgent && row.1 is StartAgent && row.0 == claim.0 && row.2 == claim.2
        && row.4 == claim.4 && row.6 == claim.6 && row.7 == claim.7
        && row.3.unwrap_or(row.2) == claim.3.unwrap_or(claim.2);
    assert(same == whole); // checks same_start_rule with startup_custody_client::check_same_start in startup_custody::every_field_but_the_end_belongs_to_the_claim
}

pub fn check_start_is_live(stored: &ActiveOpLease, now: i64) {
    let running = start_is_live(stored, false, now);
    let recovering = start_is_live(stored, true, now);
    let ghost row = lease_facts(stored);
    assert(recovering == (now < row.5) && running == (recovering && row.7 is Executing && now < row.6)); // checks start_is_live_rule with startup_custody_client::check_start_is_live in startup_custody::an_end_equal_to_now_is_too_late
}

pub fn check_same_lease(left: &ActiveOpLease, right: &ActiveOpLease) {
    let same = same_lease(left, right);
    assert(same ==> lease_facts(left).5 == lease_facts(right).5 && lease_facts(left).3 == lease_facts(right).3); // checks same_lease_rule with startup_custody_client::check_same_lease in startup_custody::only_the_exact_incumbent_renews_a_live_start
    assert(lease_facts(left) == lease_facts(right) ==> same);
}

}
