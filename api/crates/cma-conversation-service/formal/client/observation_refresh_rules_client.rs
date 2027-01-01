use cma_conversation_service::observation_refresh_rules::*;
use std::cmp::Ordering;
use vstd::prelude::*;

verus! {

pub fn refresh_uses_the_exact_token_and_strict_window() {
    let original = ("agent", "created", "host", 7);
    let wrong_agent = observation_refresh(original, ("other", "created", "host", 7), Ordering::Less, Some(true));
    let wrong_creation = observation_refresh(original, ("agent", "different", "host", 7), Ordering::Less, Some(true));
    let wrong_host = observation_refresh(original, ("agent", "created", "other", 7), Ordering::Less, Some(true));
    let wrong_epoch = observation_refresh(original, ("agent", "created", "host", 8), Ordering::Less, Some(true));
    let equal = observation_refresh(original, original, Ordering::Equal, None);
    let late = observation_refresh(original, original, Ordering::Greater, None);
    let renew = observation_refresh(original, original, Ordering::Less, None);
    let revoked = observation_refresh(original, original, Ordering::Less, Some(false));
    let inspect = observation_refresh(original, original, Ordering::Less, Some(true));
    assert(wrong_agent is Revoke && wrong_creation is Revoke && wrong_host is Revoke && wrong_epoch is Revoke && equal is Revoke && late is Revoke && renew is Renew && revoked is Revoke && inspect is InspectSnapshot); // checks observation_refresh_rule with observation_refresh_rules_client::refresh_uses_the_exact_token_and_strict_window in observation_refresh_rules::refresh_uses_the_exact_token_and_strict_window
}


pub fn retained_observation_lane_keeps_the_exact_identity_and_live_result() {
    let token = ("agent-a", "start-1", "owner-a", 9u64);
    let inspect = observation_retained_lane(token, token, None);
    let current = observation_retained_lane(token, token, Some(true));
    let stale = observation_retained_lane(token, token, Some(false));
    let agent = observation_retained_lane(token, ("agent-b", "start-1", "owner-a", 9u64), Some(true));
    let created = observation_retained_lane(token, ("agent-a", "start-2", "owner-a", 9u64), None);
    let owner = observation_retained_lane(token, ("agent-a", "start-1", "owner-b", 9u64), Some(true));
    let epoch = observation_retained_lane(token, ("agent-a", "start-1", "owner-a", 10u64), None);
    assert(inspect is InspectCurrent && current is Current && stale is Refused && agent is Refused && created is Refused && owner is Refused && epoch is Refused); // checks observation_retained_lane_rule with observation_refresh_rules_client::retained_observation_lane_keeps_the_exact_identity_and_live_result in observation_refresh_rules::retained_observation_lane_keeps_the_exact_identity_and_live_result
}

}
