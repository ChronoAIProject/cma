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

// Rule — Supplied instructions carry the exact previous value into the update, including when the instructions are empty.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures guidance_instruction_update_rule(instructions, previous, result)))]
pub fn instruction_update<T>(
    instructions: Option<&str>,
    previous: Option<T>,
) -> Option<(&str, Option<T>)> {
    let Some(text) = instructions else {
        return None;
    };
    Some((text, previous))
}

// formal: blocked — Compose the original owner bytes through the existing String formatter only for supplied instructions. | String composition | instruction_update, compose_managed | lifecycle_guidance::profile_update_distinguishes_absence_and_empty_guidance
pub fn profile_prompt_update(instructions: Option<&str>, owner: Option<&str>) -> Option<String> {
    instruction_update(instructions, owner)
        .map(|(managed, owner)| compose_managed(Some(managed), owner.unwrap_or_default()))
}
