use cma_usage::{
    measured_claim_plan, measured_lease_clock, measured_lease_fenced, measured_lease_scope,
    measured_lease_seconds, ClaimHolder,
};
use vstd::prelude::*;

verus! {

fn check_measured_lease_scope() {
    let local = measured_lease_scope("stream/", "stream/");
    assert(local); // checks measured_lease_scope_rule as export_measured_lease_scope with check_measured_lease_scope in store::measured_lease::tests::measured_lease_preserves_exact_claim_and_fence
    proof { reveal_strlit(""); reveal_strlit("s"); }
    let short = measured_lease_scope("", "s");
    let exact = measured_lease_scope("s", "");
    assert(!short && exact);
}

fn check_measured_claim_plan(member: &str) {
    let claim = measured_claim_plan(Some(member));
    assert(claim.duration_ms == 120_000); // checks measured_claim_plan_rule as export_measured_claim_plan with check_measured_claim_plan in store::measured_lease::tests::measured_lease_preserves_exact_claim_and_fence
    assert(claim.generation_min == 0 && claim.generation_end == i64::MAX && claim.generation_step == 1);
    assert(claim.holder matches ClaimHolder::Member(actual) && actual@ == member@);
    let routed = measured_claim_plan(Some("$fixture-member"));
    assert(routed.holder matches ClaimHolder::Member(actual) && actual@ == "$fixture-member"@);
    let offline = measured_claim_plan(None);
    assert(offline.holder is NextGeneration);
}

fn check_measured_lease_clock() {
    let expired = measured_lease_clock(true);
    assert(expired@ == "$lte"@); // checks measured_lease_clock_rule as export_measured_lease_clock with check_measured_lease_clock in store::measured_lease::tests::measured_lease_preserves_exact_claim_and_fence
    let active = measured_lease_clock(false);
    assert(active@ == "$gt"@);
}

fn check_measured_lease_seconds() {
    let rounded = measured_lease_seconds(1_999);
    assert(rounded == Some(1)); // checks measured_lease_seconds_rule as export_measured_lease_seconds with check_measured_lease_seconds in store::measured_lease::tests::measured_lease_preserves_exact_claim_and_fence
    let within_epoch_second = measured_lease_seconds(-999);
    let before_epoch_second = measured_lease_seconds(-1000);
    assert(within_epoch_second == Some(0) && before_epoch_second.is_none());
}

fn check_measured_lease_fenced(matched_count: u64) {
    let accepted = measured_lease_fenced(matched_count);
    assert(accepted <==> matched_count == 1); // checks measured_lease_fenced_rule as export_measured_lease_fenced with check_measured_lease_fenced in store::measured_lease::tests::measured_lease_preserves_exact_claim_and_fence
    let exact = measured_lease_fenced(1);
    let stale = measured_lease_fenced(0);
    let surplus = measured_lease_fenced(2);
    assert(exact && !stale && !surplus);
}

}
