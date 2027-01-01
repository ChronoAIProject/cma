use cma_conversation_service::observation_subscription_rules::*;
use vstd::prelude::*;

verus! {

pub fn observation_scope_requires_the_exact_live_incarnation() {
    let inspect = observation_subscription_scope(Some(true), "a", "first", "a", None);
    let allowed = observation_subscription_scope(Some(true), "a", "first", "a", Some(Some("first")));
    let other_agent = observation_subscription_scope(Some(true), "a", "first", "b", None);
    let other_incarnation = observation_subscription_scope(Some(true), "a", "first", "a", Some(Some("second")));
    let missing_incarnation = observation_subscription_scope(Some(true), "a", "first", "a", Some(None));
    let expired = observation_subscription_scope(Some(false), "a", "first", "a", None);
    let not_ready = observation_subscription_scope(None, "a", "first", "a", None);
    assert(inspect is InspectIncarnation && allowed is Allowed && other_agent is Refused && other_incarnation is Refused && missing_incarnation is Refused && expired is Refused && not_ready is Refused); // checks observation_subscription_scope_rule with observation_subscription_rules_client::observation_scope_requires_the_exact_live_incarnation in observation_subscription_rules::observation_scope_requires_the_exact_live_incarnation
}

pub fn observation_slot_applies_both_caps_and_preserves_the_successor() {
    let inspect = observation_subscription_slot(1023, None, u64::MAX);
    let no_lookup = observation_subscription_slot(1024, None, 4);
    let existing = observation_subscription_slot(1023, Some((true, 256)), 9);
    let new = observation_subscription_slot(1023, Some((false, 255)), 41);
    let no_new_lane = observation_subscription_slot(1023, Some((false, 256)), 9);
    let overflow = observation_subscription_slot(0, Some((true, 1)), u64::MAX);
    assert(inspect is InspectLane && no_lookup is Refused && (existing matches SubscriptionSlot::Allocated(id) && id == 10) && (new matches SubscriptionSlot::Allocated(id) && id == 42) && no_new_lane is Refused && overflow is Refused); // checks observation_subscription_slot_rule with observation_subscription_rules_client::observation_slot_applies_both_caps_and_preserves_the_successor in observation_subscription_rules::observation_slot_applies_both_caps_and_preserves_the_successor
}

}
