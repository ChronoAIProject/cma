//! Select versioned guidance and carry the original profile into admission.

use crate::lifecycle_guidance::{compose_managed, managed_v3};
use crate::lifecycle_guidance_rules::guidance_prepared_aligned;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_guidance_admission_spec.rs");

// formal: blocked — Select from the existing versioned instructions and evaluate the configured source only when admitted. | Lazy configured lookup and OnceLock guidance strings | guidance_prepared_aligned | lifecycle_guidance::prepared_lookup_keeps_existing_lazy_selection
pub fn prepared_admission_instructions(
    aligned: bool,
    public_reads: bool,
    configured: impl FnOnce() -> &'static str,
) -> &'static str {
    if guidance_prepared_aligned(aligned, public_reads) {
        configured()
    } else {
        managed_v3()
    }
}

/// A supplied instruction updates either the existing value or a new one.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum InstructionUpdate<'a, T> {
    Keep(Option<T>),
    Existing(&'a str, T),
    New(&'a str),
}

// Rule — Missing instructions preserve the original value. Supplied instructions keep their exact text and choose an existing or new value from its presence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_instruction_update_rule(instructions, previous, result)))]
pub fn instruction_update<T>(
    instructions: Option<&str>,
    previous: Option<T>,
) -> InstructionUpdate<'_, T> {
    let Some(text) = instructions else {
        return InstructionUpdate::Keep(previous);
    };
    match previous {
        Some(value) => InstructionUpdate::Existing(text, value),
        None => InstructionUpdate::New(text),
    }
}

// formal: blocked — Compose the original owner bytes through the existing String formatter only for supplied instructions. | String composition | instruction_update, compose_managed | lifecycle_guidance::profile_update_distinguishes_absence_and_empty_guidance
pub fn profile_prompt_update(instructions: Option<&str>, owner: Option<&str>) -> Option<String> {
    match instruction_update(instructions, owner) {
        InstructionUpdate::Keep(_) => None,
        InstructionUpdate::Existing(managed, owner) => Some(compose_managed(Some(managed), owner)),
        InstructionUpdate::New(managed) => Some(compose_managed(Some(managed), "")),
    }
}
