//! Parent identity, runtime generation and mutation window for a Workspace effect.

use cma_sandbox_domain::lease::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EffectOperation {
    Create,
    Remove,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EffectPinWindow {
    /// The row has the exact pin, or it has none and the clock passes this comparison with the deadline.
    AlreadyPinnedOrFirst {
        clock_operator: &'static str,
    },
    AlreadyPinned,
}

/// The started runtime and the retained Home that an effect is pinned to.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EffectRuntime<'a, H> {
    pub generation: u64,
    pub boot: &'a str,
    pub home: H,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures workspace_effect_parent_rule(claimed_id, parent_id, claimed_owner, parent_owner, allowed)))]
pub fn effect_parent_matches(
    claimed_id: &str,
    parent_id: &str,
    claimed_owner: &str,
    parent_owner: &str,
) -> bool {
    claimed_id == parent_id && claimed_owner == parent_owner
}

#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures workspace_effect_kind_rule(status, operation, kind)))]
pub fn effect_kind(
    status: &str,
    operation: EffectOperation,
) -> Option<(&'static str, &'static str)> {
    match operation {
        EffectOperation::Create if status == "preparing" => Some(("preparing", "create_workspace")),
        EffectOperation::Remove if status == "removing" => Some(("removing", "remove_workspace")),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures workspace_effect_generation_rule(observed, retained, generation)))]
pub fn effect_generation(observed: Option<u64>, retained: u64) -> Option<u64> {
    match observed {
        Some(generation) if generation > 0 && generation == retained => Some(generation),
        _ => None,
    }
}

/// An effect needs the retained generation, a boot identity and an attached Home.
#[cfg_attr(verus_keep_ghost, verus_spec(runtime => ensures workspace_effect_runtime_rule(observed, retained, boot, home, runtime)))]
pub fn effect_runtime<'a, H>(
    observed: Option<u64>,
    retained: u64,
    boot: Option<&'a str>,
    home: Option<H>,
) -> Option<EffectRuntime<'a, H>> {
    match (effect_generation(observed, retained), boot, home) {
        (Some(generation), Some(boot), Some(home)) if !boot.is_empty() => Some(EffectRuntime {
            generation,
            boot,
            home,
        }),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(window => ensures workspace_effect_window_rule(phase, window)))]
pub fn effect_pin_window(phase: OpExecPhase) -> EffectPinWindow {
    match phase {
        OpExecPhase::Executing => EffectPinWindow::AlreadyPinnedOrFirst {
            clock_operator: "$lt",
        },
        OpExecPhase::FencingRollback => EffectPinWindow::AlreadyPinned,
    }
}
