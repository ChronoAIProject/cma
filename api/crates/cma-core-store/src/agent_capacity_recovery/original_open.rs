//! Qualify the captured original Open receipt for a retained recovery carrier.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("original_open_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedOpenFields<'a> {
    pub effect_key: &'a str,
    pub request_digest: &'a str,
    pub completed_at: &'a str,
}

/// The conventional Open effect key needs only the retained receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(needed => ensures recovery_numbered_open_rule(effect_key, conventional_key, needed)))]
pub fn recovery_numbered_open_required(effect_key: &str, conventional_key: &str) -> bool {
    effect_key != conventional_key
}

/// Rehydrate only the exact receipt held by the original conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_original_open_rule(current, retained, current_conversation, expected_conversation, allowed)))]
pub fn recovery_original_open_matches(
    current: RetainedOpenFields<'_>,
    retained: RetainedOpenFields<'_>,
    current_conversation: Option<&str>,
    expected_conversation: &str,
) -> bool {
    matches!(current_conversation, Some(current) if current == expected_conversation)
        && current.effect_key == retained.effect_key
        && current.request_digest == retained.request_digest
        && current.completed_at == retained.completed_at
}
