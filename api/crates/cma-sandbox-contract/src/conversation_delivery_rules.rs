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

// Rule — Require both original watch shapes and read ownership in progress-before-history order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires
        watch_shapes_match(progress, history, retained_progress, retained_history)
            ==> progress_owned.requires(()) && watch_owner_unique(progress_owned),
        watch_shapes_match(progress, history, retained_progress, retained_history)
            && progress_owned.ensures((), true)
            ==> history_owned.requires(()) && watch_owner_unique(history_owned),
    ensures watch_observation_rule(
        progress, history, retained_progress, retained_history, progress_owned, history_owned, result,
    ),
))]
pub fn watch_observation_allowed(
    progress: bool,
    history: bool,
    retained_progress: bool,
    retained_history: bool,
    progress_owned: impl FnOnce() -> bool,
    history_owned: impl FnOnce() -> bool,
) -> bool {
    progress == retained_progress
        && history == retained_history
        && progress_owned()
        && history_owned()
}
