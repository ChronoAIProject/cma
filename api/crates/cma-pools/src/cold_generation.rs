//! Generation selection for an on-demand pool's durable target.

use crate::warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus, WarmPoolTarget};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cold_generation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_COLD_GENERATIONS: u64 = 1_024;

/// What to do with the currently planned generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColdGenerationStep {
    UseCurrent,
    Advance(u64),
    Exhausted,
}

/// Keep a missing target or a non-retired cold target for this lane. Otherwise advance once
/// when the generation and attempt bounds both allow it.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures cold_generation_rule(target, lane, generation, observed_count, r)))]
pub fn cold_generation_step(
    target: Option<&WarmPoolTarget>,
    lane: WarmPoolLane,
    generation: u64,
    observed_count: u64,
) -> ColdGenerationStep {
    let occupied = match target {
        Some(target) => {
            !matches!(target.mode, WarmPoolMode::OnDemandCold)
                || lane.is_machine() != target.lane_machine
                || matches!(target.status, WarmPoolStatus::Retired)
        }
        None => false,
    };
    if !occupied {
        return ColdGenerationStep::UseCurrent;
    }
    if observed_count >= MAX_COLD_GENERATIONS {
        return ColdGenerationStep::Exhausted;
    }
    match generation.checked_add(1) {
        Some(next) => ColdGenerationStep::Advance(next),
        None => ColdGenerationStep::Exhausted,
    }
}
