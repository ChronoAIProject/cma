//! Admission and retained payload selection for the event context of a binding.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("event_context_rules_spec.rs");

// Rule — Only the exact currently authorized binding may reach the retained record.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures event_context_binding_rule(binding, authorized, allowed)))]
pub fn event_context_binding(binding: &str, authorized: Option<&str>) -> bool {
    match authorized {
        Some(current) => current == binding,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedEventContext<T> {
    Found(T),
    WrongEventKey,
    MissingPayload,
}

// Rule — Release the original payload only for the exact requested event key.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures event_context_payload_rule(requested, retained, &payload, &read)))]
pub fn event_context_payload<T>(
    requested: &str,
    retained: Option<&str>,
    payload: Option<T>,
) -> RetainedEventContext<T> {
    match retained {
        Some(key) if key == requested => match payload {
            Some(payload) => RetainedEventContext::Found(payload),
            None => RetainedEventContext::MissingPayload,
        },
        _ => RetainedEventContext::WrongEventKey,
    }
}

// Rule — A released legacy lookup keeps its result, but the final fence refusal always wins.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures event_context_legacy_release_rule(&read, &fence, &result)))]
pub fn event_context_legacy_release<Record, Error>(
    read: Result<Option<Record>, Error>,
    fence: Result<(), Error>,
) -> Result<Option<Record>, Error> {
    fence?;
    read
}
