//! Preserve the exact captured source and select the original generation fence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_authority_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsageCheckpointAuthority {
    pub sandbox_id: String,
    pub owner: String,
    pub created_at: String,
    pub retired: bool,
    pub generation: Option<u64>,
    pub operation: Option<(String, u64)>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CheckpointAuthorityPlan {
    Unchanged,
    Superseded,
    ObserveUnfenced,
    FenceGeneration(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures checkpoint_authority_rule(captured, current, plan)))]
pub fn checkpoint_authority(
    captured: Option<&UsageCheckpointAuthority>,
    current: Option<&UsageCheckpointAuthority>,
) -> CheckpointAuthorityPlan {
    let Some(current) = current else {
        return if captured.is_some() {
            CheckpointAuthorityPlan::Superseded
        } else {
            CheckpointAuthorityPlan::Unchanged
        };
    };
    if let Some(captured) = captured {
        let operation_matches = match (&captured.operation, &current.operation) {
            (Some((old_id, old_fence)), Some((new_id, new_fence))) => {
                old_id.as_str() == new_id.as_str() && old_fence == new_fence
            }
            (None, None) => true,
            _ => false,
        };
        if captured.sandbox_id.as_str() != current.sandbox_id.as_str()
            || captured.owner.as_str() != current.owner.as_str()
            || captured.created_at.as_str() != current.created_at.as_str()
            || captured.retired != current.retired
            || captured.generation != current.generation
            || !operation_matches
        {
            return CheckpointAuthorityPlan::Superseded;
        }
    }
    match current.generation {
        Some(generation) if !current.retired => CheckpointAuthorityPlan::FenceGeneration(generation),
        _ => CheckpointAuthorityPlan::ObserveUnfenced,
    }
}
