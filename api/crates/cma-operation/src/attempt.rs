//! Decisions before sending an effect under an admitted operation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attempt_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectOpening {
    WaitForCleanup,
    SampleBudget,
}

/// Rule — A fenced rollback waits for cleanup before taking any effect budget or dispatching.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_opening_result(fencing_rollback, result)))]
pub fn effect_opening(fencing_rollback: bool) -> EffectOpening {
    if fencing_rollback {
        EffectOpening::WaitForCleanup
    } else {
        EffectOpening::SampleBudget
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectBudget<B> {
    FenceExpired,
    Proceed(B),
}

/// Rule — A missing budget fences the attempt. An available budget is passed through unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_budget_result(observed, result)))]
pub fn effect_budget<B>(observed: Option<B>) -> EffectBudget<B> {
    match observed {
        None => EffectBudget::FenceExpired,
        Some(budget) => EffectBudget::Proceed(budget),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreparedEffect {
    Settled,
    ResolveTarget,
}

/// Rule — A completed prepared transfer settles the attempt without ordinary target resolution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prepared_effect_result(transferred, result)))]
pub fn prepared_effect(transferred: bool) -> PreparedEffect {
    if transferred {
        PreparedEffect::Settled
    } else {
        PreparedEffect::ResolveTarget
    }
}
