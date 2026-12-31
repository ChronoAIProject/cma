use cma_sandbox_ops::unpublished_recovery_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_recovery_source_binding_rule(boot: Option<&str>, original: &str) {
    let valid = recovery_source_binding("runtime", "runtime", Some(3), 3, boot, original, "sandbox", "sandbox");
    assert(valid && boot.is_some() ==> boot.unwrap()@ == original@);
    let valid = recovery_source_binding("runtime", "runtime", Some(3), 3, Some("boot"), "boot", "sandbox", "sandbox");
    assert(valid);
    let missing = recovery_source_binding("runtime", "runtime", Some(3), 3, None, "boot", "sandbox", "sandbox");
    assert(!missing); // checks recovery_source_binding_rule with unpublished_recovery::check_recovery_source_binding_rule in unpublished_recovery::recovery_source_binding_rule
}

pub fn check_recovery_source_observation_rule(actual: &str, expected: &str, generation: u64, running: bool) {
    let valid = recovery_source_observation(actual, expected, generation, 3, "sandbox", "sandbox", running);
    assert(valid ==> actual@ == expected@ && generation == 3);
    let running = recovery_source_observation("runtime", "runtime", 3, 3, "sandbox", "sandbox", true);
    assert(running);
    let stopped = recovery_source_observation("runtime", "runtime", 3, 3, "sandbox", "sandbox", false);
    assert(!stopped); // checks recovery_source_observation_rule with unpublished_recovery::check_recovery_source_observation_rule in unpublished_recovery::recovery_source_observation_rule
}

pub fn check_recovery_source_home_rule(actual: &str, expected: &str) {
    proof { reveal_strlit("home"); reveal_strlit("foreign"); }
    let valid = recovery_source_home(actual, expected);
    assert(actual@ == expected@ ==> valid);
    let original = recovery_source_home("home", "home");
    assert(original);
    let foreign = recovery_source_home("foreign", "home");
    assert(!foreign); // checks recovery_source_home_rule with unpublished_recovery::check_recovery_source_home_rule in unpublished_recovery::recovery_source_home_rule
}

pub fn check_recovery_source_status_rule(boot: &str, original: &str, pending: bool) {
    proof { reveal_strlit("boot"); reveal_strlit("replacement"); }
    let status = recovery_source_status(boot, original, pending);
    assert(status is Ready ==> boot@ == original@ && !pending);
    let ready = recovery_source_status("boot", "boot", false);
    assert(ready is Ready);
    let pending = recovery_source_status("boot", "boot", true);
    assert(pending is RestorePending);
    let changed = recovery_source_status("replacement", "boot", true);
    assert(changed is BootMismatch); // checks recovery_source_status_rule with unpublished_recovery::check_recovery_source_status_rule in unpublished_recovery::recovery_source_status_rule
}

pub fn check_legacy_recovery_age_rule(now: u64, failed: u64) {
    let eligible = legacy_recovery_aged(now, failed);
    assert(now as int - failed as int >= 60 ==> eligible);
    let eligible = legacy_recovery_aged(100, 40);
    assert(eligible);
    let early = legacy_recovery_aged(99, 40);
    assert(!early); // checks legacy_recovery_age_rule with unpublished_recovery::check_legacy_recovery_age_rule in unpublished_recovery::legacy_recovery_age_rule
}

pub fn check_empty_recovery_evidence_rule(absent: bool, histories: usize) {
    let eligible = empty_recovery_evidence(absent, histories);
    assert(eligible ==> absent);
    let eligible = empty_recovery_evidence(true, 0);
    assert(eligible);
    let history = empty_recovery_evidence(true, 1);
    assert(!history); // checks empty_recovery_evidence_rule with unpublished_recovery::check_empty_recovery_evidence_rule in unpublished_recovery::empty_recovery_evidence_rule
}

pub fn check_receiver_context_current_rule(matches: bool, expiry: i64, observed_expiry: i64) {
    let current = receiver_context_current(matches, expiry, observed_expiry);
    assert(current ==> matches);
    let current = receiver_context_current(true, 100, 101);
    assert(current);
    let shortened = receiver_context_current(true, 100, 99);
    assert(!shortened); // checks receiver_context_current_rule with unpublished_recovery::check_receiver_context_current_rule in unpublished_recovery::receiver_context_current_rule
}

pub fn check_receiver_lease_live_rule(now: i64, expiry: i64) {
    let live = receiver_lease_live(now, expiry);
    assert(now < expiry ==> live);
    let live = receiver_lease_live(99, 100);
    assert(live);
    let expired = receiver_lease_live(100, 100);
    assert(!expired); // checks receiver_lease_live_rule with unpublished_recovery::check_receiver_lease_live_rule in unpublished_recovery::receiver_lease_live_rule
}

pub fn check_revive_custody_estimate_rule(sample: i64, elapsed: i64, expiry: i64, deadline: i64) {
    let estimate = revive_custody_estimate(sample, elapsed, expiry, deadline);
    assert(estimate.is_some() ==> estimate.unwrap() < expiry);
    let estimate = revive_custody_estimate(100, 9, 111, 110);
    assert(estimate == Some(109));
    let deadline = revive_custody_estimate(100, 10, 111, 110);
    assert(deadline.is_none()); // checks revive_custody_estimate_rule with unpublished_recovery::check_revive_custody_estimate_rule in unpublished_recovery::revive_custody_estimate_rule
}
}
