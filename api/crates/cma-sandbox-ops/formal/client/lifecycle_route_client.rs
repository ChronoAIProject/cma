use cma_sandbox_ops::lifecycle_route_rules::{lifecycle_child_admission, lifecycle_route_member, lifecycle_routing_effect, LifecycleRoutingEffect};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_route_member_rule() {
    let installed = lifecycle_route_member(Some("owner"), Some("fixture"));
    let empty = lifecycle_route_member(Some(""), Some("fixture"));
    let fixture = lifecycle_route_member(None, Some("fixture"));
    let missing = lifecycle_route_member(None, None);
    let ghost exact = installed.is_some() && installed.unwrap()@ == "owner"@
        && empty.is_some() && empty.unwrap()@ == ""@
        && fixture.is_some() && fixture.unwrap()@ == "fixture"@
        && missing.is_none();
    assert(exact); // checks lifecycle_route_member_rule with check_lifecycle_route_member_rule in lifecycle_readiness::lifecycle_routing_keeps_the_original_member_and_token
}

pub fn check_lifecycle_child_admission_rule() {
    let member_present = lifecycle_child_admission(Some(""), "lease");
    let member_missing = lifecycle_child_admission(None, "lease");
    let empty_token = lifecycle_child_admission(Some("owner"), "");
    let ghost exact = member_present.is_some() && member_present.unwrap()@ == "lease"@
        && member_missing.is_none() && empty_token.is_some() && empty_token.unwrap()@ == ""@;
    assert(exact); // checks lifecycle_child_admission_rule with check_lifecycle_child_admission_rule in lifecycle_readiness::lifecycle_routing_keeps_the_original_member_and_token
}

pub fn check_lifecycle_routing_effect_rule() {
    let missing = lifecycle_routing_effect(None::<u64>);
    let first = lifecycle_routing_effect(Some(41u64));
    let second = lifecycle_routing_effect(Some(72u64));
    let ghost exact = missing is Unscoped
        && match first { LifecycleRoutingEffect::Scoped(scope) => scope == 41u64, _ => false }
        && match second { LifecycleRoutingEffect::Scoped(scope) => scope == 72u64, _ => false };
    assert(exact); // checks lifecycle_routing_effect_rule with check_lifecycle_routing_effect_rule in lifecycle_readiness::lifecycle_routing_keeps_the_original_member_and_token
}

}
