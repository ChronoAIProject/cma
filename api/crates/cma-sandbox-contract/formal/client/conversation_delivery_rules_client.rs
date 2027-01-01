use cma_sandbox_contract::conversation_delivery_rules::{
    delivery_route, watch_allowed, watch_observation_allowed, DeliveryRoute, HandlerResult,
};
use vstd::prelude::*;

verus! {

pub fn check_delivery_route() {
    let conflict = delivery_route(true, true, false, HandlerResult::IdentityConflict);
    assert(conflict == DeliveryRoute::RefuseAndContinue); // checks conversation_delivery_rule with conversation_delivery_rules_client::check_delivery_route in conversation_delivery_rules::delivery_reply_preserves_the_original_close_and_refusal_order
    let prompt = delivery_route(false, false, true, HandlerResult::PromptNotWritten);
    assert(prompt == DeliveryRoute::RefuseAndClose);
    let conflict = delivery_route(true, false, false, HandlerResult::IdentityConflict);
    assert(conflict == DeliveryRoute::AmbiguousAndClose);
    let ordinary = delivery_route(false, false, false, HandlerResult::Unsupported);
    assert(ordinary == DeliveryRoute::AmbiguousAndClose);
}

pub fn check_watch_allowed() {
    let missing = watch_allowed(false, None);
    assert(missing); // checks conversation_watch_rule with conversation_delivery_rules_client::check_watch_allowed in conversation_delivery_rules::watch_refuses_legacy_and_foreign_owners
    let legacy = watch_allowed(true, None);
    assert(!legacy);
    let foreign = watch_allowed(true, Some(false));
    assert(!foreign);
    let owned = watch_allowed(true, Some(true));
    assert(owned);
}


pub fn check_watch_observation() {
    let foreign_history = watch_observation_allowed(
        true, true, true, true,
        #[verus_spec(owned: bool => ensures owned)]
        || true,
        #[verus_spec(owned: bool => ensures !owned)]
        || false,
    );
    assert(!foreign_history); // checks watch_observation_rule with conversation_delivery_rules_client::check_watch_observation in conversation_delivery_rules::watch_observation_checks_shapes_then_both_owners
    let missing_history = watch_observation_allowed(
        true, true, true, false,
        #[verus_spec(owned: bool => ensures owned)]
        || true,
        #[verus_spec(owned: bool => ensures owned)]
        || true,
    );
    assert(!missing_history);
    let owned = watch_observation_allowed(
        true, false, true, false,
        #[verus_spec(owned: bool => ensures owned)]
        || true,
        #[verus_spec(owned: bool => ensures owned)]
        || true,
    );
    assert(owned);
}

}
