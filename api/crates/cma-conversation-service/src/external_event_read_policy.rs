#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("external_event_read_policy_spec.rs");

// Rule — Return the original binding proof only if it authorizes this exact binding.
#[cfg_attr(verus_keep_ghost, verus_spec(authorized => ensures event_binding_matches_rule(expected, proof_binding, authorized)))]
pub fn event_binding_matches<T: Copy>(expected: &str, proof_binding: Option<(&str, T)>) -> Option<T> {
    match proof_binding {
        Some((binding, proof)) if binding == expected => Some(proof),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventContext<T> {
    ReadContext,
    Corrupt,
    Retain(T),
}

// Rule — Read the context only for the exact stored event key. Return the original context or its corruption refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retained_event_context_rule(expected, stored, context, result),
))]
pub fn retained_event_context<T: Copy>(
    expected: &str,
    stored: Option<&str>,
    context: Option<Option<T>>,
) -> EventContext<T> {
    let Some(key) = stored else {
        return EventContext::Corrupt;
    };
    if key != expected {
        return EventContext::Corrupt;
    }
    match context {
        None => EventContext::ReadContext,
        Some(None) => EventContext::Corrupt,
        Some(Some(context)) => EventContext::Retain(context),
    }
}

// Rule — Use the exact retained record when found. Absence is the fixed not-found refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(out => ensures retained_event_record_rule(record, out)))]
pub fn retained_event_record<T>(record: Option<T>) -> Result<T, ()> {
    match record {
        Some(record) => Ok(record),
        None => Err(()),
    }
}
