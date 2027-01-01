use cma_sandbox_contract::conversation_delivery_rules::{
    delivery_route, watch_allowed, DeliveryRoute, HandlerResult,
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

}
