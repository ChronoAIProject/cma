//! Choose whether to reuse or allocate durable runtime generation custody.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_generation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeGenerationPlan {
    Replay(u64),
    Reserve(u64),
    Refuse,
}

/// Existing custody wins. An admitted transition pins its generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_generation_plan_rule(existing, pinned, high_water, minimum, result)))]
pub fn plan_runtime_generation(
    existing: Option<u64>,
    pinned: Option<u64>,
    high_water: u64,
    minimum: u64,
) -> RuntimeGenerationPlan {
    use RuntimeGenerationPlan::*;
    if let Some(generation) = existing {
        return Replay(generation);
    }
    if let Some(generation) = pinned {
        return if generation >= minimum {
            Reserve(generation)
        } else {
            Refuse
        };
    }
    match high_water.checked_add(1) {
        Some(successor) => Reserve(if successor >= minimum {
            successor
        } else {
            minimum
        }),
        None => Refuse,
    }
}
