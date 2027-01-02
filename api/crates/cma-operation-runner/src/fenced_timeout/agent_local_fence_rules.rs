//! Fence a local receiver using its generation and authority watermark.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("agent_local_fence_rules_spec.rs");

/// Watermark and entries to change under the same registry lock.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalFenceUpdate {
    pub generation: u64,
    pub fence: u64,
    pub remove_active: bool,
    pub remove_staged: bool,
}

// Rule — An older receiver fence changes neither the watermark nor the active or staged entry.
#[cfg_attr(verus_keep_ghost, verus_spec(update => ensures
    agent_local_fence_result(watermark, requested_generation, fence, active, staged, update),
))]
pub fn agent_local_fence(
    watermark: Option<(u64, u64)>,
    requested_generation: Option<u64>,
    fence: u64,
    active: Option<(u64, u64)>,
    staged: Option<(u64, u64)>,
) -> Option<LocalFenceUpdate> {
    let (previous_generation, previous_fence) = watermark.unwrap_or((0, 0));
    let generation = requested_generation.unwrap_or(previous_generation);
    if generation < previous_generation
        || (generation == previous_generation && fence < previous_fence)
    {
        return None;
    }
    let remove_active = matches!(active, Some((generation, authority))
        if authority <= fence && (requested_generation.is_none() || requested_generation == Some(generation)));
    let remove_staged = matches!(staged, Some((generation, authority))
        if authority <= fence && (requested_generation.is_none() || requested_generation == Some(generation)));
    Some(LocalFenceUpdate {
        generation,
        fence,
        remove_active,
        remove_staged,
    })
}
