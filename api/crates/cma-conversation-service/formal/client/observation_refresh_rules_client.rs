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

}
