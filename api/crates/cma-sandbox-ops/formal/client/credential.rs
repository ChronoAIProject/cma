use cma_sandbox_ops::worker::credential_rules::*;

verus! {
pub fn check_pending_replacement_rule(leased: bool, managed: bool, generation: u64, pending: u64, key: &str, previous: Option<&str>) {
    let eligible = pending_replacement(leased, managed, generation, pending, previous, key);
    assert(eligible ==> !leased && managed && generation == pending);
    let eligible = pending_replacement(false, true, 7, 7, Some("old"), "new");
    assert(eligible);
    let refused = pending_replacement(false, true, 7, 7, Some("same"), "same");
    assert(!refused); // checks pending_replacement_rule with check_pending_replacement_rule in credential::pending_replacement_rule
}
pub fn check_credential_delivery_rule(active: bool, bound: bool, exact: bool, generation: u64, pending: u64, current_time: bool) {
    let allowed = credential_delivery(active, bound, exact, generation, pending, None, "new", current_time);
    assert(allowed ==> active && bound && exact && generation == pending && current_time);
    let allowed = credential_delivery(true, true, true, 7, 7, Some("old"), "new", true);
    assert(allowed);
    let refused = credential_delivery(true, true, false, 7, 7, Some("old"), "new", true);
    assert(!refused); // checks credential_delivery_rule with check_credential_delivery_rule in credential::credential_delivery_rule
}
pub fn check_credential_scope_rule(pending: &str, effective: &str) {
    let allowed = credential_scope(pending, effective);
    assert(allowed ==> pending@ == effective@);
    let allowed = credential_scope("current", "current");
    assert(allowed);
    let refused = credential_scope("old", "current");
    assert(!refused); // checks credential_scope_rule with check_credential_scope_rule in credential::credential_scope_rule
}
pub fn check_rotation_generation_rule(generation: u64) {
    let fence = rotation_generation(generation);
    assert(fence.is_some() ==> fence.unwrap() == generation && generation > 0);
    let fence = rotation_generation(7);
    assert(fence == Some(7));
    let refused = rotation_generation(0);
    assert(refused.is_none()); // checks rotation_generation_rule with check_rotation_generation_rule in credential::rotation_generation_rule
}
pub fn check_credential_revision_rule(revision: u64) {
    let next = credential_revision(revision);
    assert(next.is_some() ==> next.unwrap() as int == revision as int + 1);
    let next = credential_revision(7);
    assert(next == Some(8));
    let refused = credential_revision(u64::MAX);
    assert(refused.is_none()); // checks credential_revision_rule with check_credential_revision_rule in credential::credential_revision_rule
}
pub fn check_managed_delivery_valid_rule(now: u64, expiry: u64, margin: u64) {
    let allowed = managed_delivery_valid(now, Some(expiry), margin);
    assert(allowed ==> expiry as int > now as int + margin as int);
    let allowed = managed_delivery_valid(100, Some(401), 300);
    assert(allowed);
    let expired = managed_delivery_valid(100, Some(400), 300);
    assert(!expired); // checks managed_delivery_valid_rule with check_managed_delivery_valid_rule in credential::managed_delivery_valid_rule
}
pub fn check_credential_rotation_due_rule(issued: u64, expiry: u64, age: u64, margin: u64) {
    let due = credential_rotation_due(issued, expiry, age, margin);
    assert(due.is_some() ==> due.unwrap() as int <= issued as int + age as int);
    let expiry_first = credential_rotation_due(100, 410, 400, 300);
    assert(expiry_first == Some(110)); // checks credential_rotation_due_rule with check_credential_rotation_due_rule in credential::credential_rotation_due_rule
    let invalid = credential_rotation_due(100, 299, 400, 300);
    assert(invalid.is_none());
}
}
