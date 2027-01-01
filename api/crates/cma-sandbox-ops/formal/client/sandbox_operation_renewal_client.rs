use cma_sandbox_domain::lease::{
    lease_facts as watched_lease_facts, ActiveOpLease as WatchedLease,
};
use cma_sandbox_ops::sandbox_operation_renewal_rules::matching_watch_lease;

verus! {
pub fn check_matching_watch_lease_rule(original: &WatchedLease, confirmed: &WatchedLease) {
    let accepted = matching_watch_lease(original, confirmed);
    let ghost old = watched_lease_facts(original);
    let ghost new = watched_lease_facts(confirmed);
    let ghost same = old.0 == new.0 && old.1 == new.1 && old.2 == new.2 && old.3 == new.3
        && old.4 == new.4 && old.6 == new.6 && old.7 == new.7;
    let ghost exact = match &accepted {
        Some(lease) => same && watched_lease_facts(lease) == new,
        None => !same,
    };
    assert(exact); // checks matching_watch_lease_rule with check_matching_watch_lease_rule in sandbox_operation_renewal::watch_retains_the_raw_origin_and_takes_the_confirmed_expiry
}
}
