use cma_sandbox_adapter::funding_policy::*;
use vstd::prelude::*;

verus! {

pub fn checks_exact_funding_window() {
    let now = funding_window(50, 50);
    let ends = funding_window(50, 380);
    let exceeds = funding_window(50, 381);
    let last_second = funding_window(u64::MAX - 1, u64::MAX);
    let backwards = funding_window(u64::MAX, 0);
    assert(!now && ends && !exceeds && last_second && !backwards); // checks funding_window_rule with native_funding::checks_exact_funding_window in native_funding::funding_does_not_format_expired_or_unbounded_deadlines
}

pub fn checks_exact_retain_policy() {
    let retained = funding_retains_home(Some("Retain"));
    let deleted = funding_retains_home(Some("Delete"));
    let absent = funding_retains_home(None);
    assert(retained && !deleted && !absent); // checks funding_retains_home_rule with native_funding::checks_exact_retain_policy in native_funding::funding_renewal_preserves_the_observed_fence
}

pub fn checks_null_or_explicit_policy_before_renewing() {
    let retained = funding_policy_admission(Some("Retain"), false);
    let null = funding_policy_admission(None, true);
    let malformed = funding_policy_admission(None, false);
    let other = funding_policy_admission(Some("Delete"), false);
    assert(retained && null && !malformed && !other); // checks funding_policy_admission_rule with native_funding::checks_null_or_explicit_policy_before_renewing in native_funding::funding_renewal_preserves_the_observed_fence
}

pub fn checks_funded_deadline_precedence() {
    let expired = funding_renewal(30, 30, 90);
    let expired_but_longer = funding_renewal(30, 31, 10);
    let exact = funding_renewal(80, 30, 80);
    let covered = funding_renewal(90, 30, 80);
    let extend = funding_renewal(80, 30, 90);
    assert((expired is Expired) && (expired_but_longer is Expired) && (exact is AlreadyCovered) && (covered is AlreadyCovered) && (extend is Extend)); // checks funding_renewal_rule with native_funding::checks_funded_deadline_precedence in native_funding::funding_renewal_preserves_the_observed_fence
}

pub fn checks_uid_deadline_and_policy_in_provider_reply() {
    let exact = funding_confirmation(Some("uid"), Some("uid"), "expected", Some("expected"), Some("Retain"));
    let foreign = funding_confirmation(Some("uid"), Some("replacement"), "expected", Some("expected"), Some("Retain"));
    let later = funding_confirmation(Some("uid"), Some("uid"), "expected", Some("later"), Some("Retain"));
    let wrong_policy = funding_confirmation(Some("uid"), Some("uid"), "expected", Some("expected"), Some("Delete"));
    let both_absent = funding_confirmation(None, None, "expected", Some("expected"), Some("Retain"));
    assert(exact && !foreign && !later && !wrong_policy && both_absent); // checks funding_confirmation_rule with native_funding::checks_uid_deadline_and_policy_in_provider_reply in native_funding::funding_renewal_preserves_the_observed_fence
}

}
