//! Exact input delivery and observation decisions shared by both writers.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("conversation_delivery_rules_spec.rs");

/// Typed status observed from one actual handler result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandlerResult {
    Written,
    Unsupported,
    IdentityConflict,
    PromptNotWritten,
    Failure,
}

/// The original reply and whether its input writer closes after sending it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryRoute {
    Written,
    RefuseAndContinue,
    RefuseAndClose,
    AmbiguousAndClose,
}

// Rule — Report an exact pre-write refusal only for the original request and error combination.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures conversation_delivery_rule(configuring, refreshing, prompt, result, route)))]
pub fn delivery_route(
    configuring: bool, refreshing: bool, prompt: bool, result: HandlerResult,
) -> DeliveryRoute {
    match result {
        HandlerResult::Written => DeliveryRoute::Written,
        HandlerResult::Unsupported if configuring => DeliveryRoute::RefuseAndContinue,
        HandlerResult::IdentityConflict if refreshing => DeliveryRoute::RefuseAndContinue,
        HandlerResult::PromptNotWritten if prompt => DeliveryRoute::RefuseAndClose,
        _ => DeliveryRoute::AmbiguousAndClose,
    }
}

// Rule — A missing watch is optional, but a present watch must have an admitted owner in the same policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conversation_watch_rule(actual, same_owner, result)))]
pub fn watch_allowed(actual: bool, same_owner: Option<bool>) -> bool {
    match same_owner {
        None => !actual,
        Some(owned) => actual && owned,
    }
}
