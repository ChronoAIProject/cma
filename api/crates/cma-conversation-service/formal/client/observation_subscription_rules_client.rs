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


pub fn observation_notice_errors_end_subscriptions_before_custody_checks() {
    let ended = observation_subscription_current(true, None);
    let inspect = observation_subscription_current(false, None);
    let available = observation_subscription_current(false, Some(false));
    let lost = observation_subscription_current(false, Some(true));
    let overridden = observation_subscription_current(true, Some(false));
    assert(ended is Ended && inspect is InspectCustody && available is Current && lost is Ended && overridden is Ended); // checks observation_subscription_current_rule with observation_subscription_rules_client::observation_notice_errors_end_subscriptions_before_custody_checks in observation_subscription_rules::observation_notice_errors_end_subscriptions_before_custody_checks
}

pub fn observation_custody_checks_lease_then_store_then_unavailable_notice() {
    let no_lease = observation_subscription_custody(false, None, None);
    let inspect_store = observation_subscription_custody(true, None, None);
    let not_ready = observation_subscription_custody(true, Some(false), None);
    let inspect_notice = observation_subscription_custody(true, Some(true), None);
    let unavailable = observation_subscription_custody(true, Some(true), Some(true));
    let ordinary_notice = observation_subscription_custody(true, Some(true), Some(false));
    assert(no_lease is Lost && inspect_store is InspectStore && not_ready is Lost && inspect_notice is InspectNotice && unavailable is Lost && ordinary_notice is Held); // checks observation_subscription_custody_rule with observation_subscription_rules_client::observation_custody_checks_lease_then_store_then_unavailable_notice in observation_subscription_rules::observation_custody_checks_lease_then_store_then_unavailable_notice
}

pub fn observation_routed_agent_keeps_the_exact_live_scope() {
    let current = 72u64;
    let expired = 31u64;
    let held = observation_routed_agent(true, &current);
    let refused = observation_routed_agent(false, &expired);
    assert(held == Some(&current) && refused == None); // checks observation_routed_agent_rule with observation_subscription_rules_client::observation_routed_agent_keeps_the_exact_live_scope in observation_subscription_rules::observation_routed_agent_keeps_the_exact_live_scope
}

pub fn observation_notice_reaches_only_the_current_subscription_and_preserves_result() {
    let revoked = observation_notice::<u64, u8>(false, Some(Some(Ok(13))));
    let inspect = observation_notice::<u64, u8>(true, None);
    let missing = observation_notice::<u64, u8>(true, Some(None));
    let received = observation_notice::<u64, u8>(true, Some(Some(Ok(99))));
    let failed = observation_notice::<u64, u8>(true, Some(Some(Err(31))));
    assert(revoked is Ended && inspect is Inspect && missing is Ended && (received matches ObservationNotice::Deliver(Ok(header)) && header == 99) && (failed matches ObservationNotice::Deliver(Err(error)) && error == 31)); // checks observation_notice_rule with observation_subscription_rules_client::observation_notice_reaches_only_the_current_subscription_and_preserves_result in observation_subscription_rules::observation_notice_reaches_only_the_current_subscription_and_preserves_result
}

}
