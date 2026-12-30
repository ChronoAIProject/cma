use cma_auth::account_access_rules::{
    allows_retained_owner_access, owner_link_has_required_services, owner_link_previous_matches,
};
use vstd::prelude::*;

verus! {

pub fn check_owner_link_services(count: usize) {
    let allowed = owner_link_has_required_services(count);
    let empty = owner_link_has_required_services(0);
    let single = owner_link_has_required_services(1);
    assert((allowed ==> count > 0) && !empty && single); // checks owner_link_requires_services_rule with check_owner_link_services in owner_link_request::owner_link_requires_any_service_and_exact_previous_text
}

pub fn check_owner_link_previous(current: &str, previous: Option<&str>) {
    let matches = owner_link_previous_matches(current, previous);
    let fresh = owner_link_previous_matches("/current", None);
    let same = owner_link_previous_matches("/current", Some("/current"));
    let stale = owner_link_previous_matches("/current", Some("/stale"));
    proof {
        reveal_strlit("/current");
        reveal_strlit("/stale");
    }
    assert((matches ==> (previous matches Some(prior) ==> prior@ == current@))
        && fresh && same && !stale); // checks owner_link_previous_matches_rule with check_owner_link_previous in owner_link_request::owner_link_requires_any_service_and_exact_previous_text
}

pub fn check_retained_owner_access() {
    let eligible = allows_retained_owner_access(true, true);
    let other = allows_retained_owner_access(false, true);
    let no_access = allows_retained_owner_access(true, false);
    assert(eligible && !other && !no_access); // checks retained_owner_access_rule with check_retained_owner_access in owner_link_request::owner_link_requires_verified_owner_and_sandbox_access
}

}
