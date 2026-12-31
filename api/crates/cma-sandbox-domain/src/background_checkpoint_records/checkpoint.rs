//! The complete durable background checkpoint saved by the Sandbox aggregate.

use cma_runtime_wire::home_request_equality::RetainedHomeRequest;
use serde::{Deserialize, Serialize};

use super::{
    same_background_checkpoint_plan, same_background_checkpoint_progress,
    same_background_checkpoint_work, BackgroundCheckpointWork, SandboxBackgroundCheckpointPlan,
    SandboxBackgroundCheckpointProgress,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("checkpoint_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxBackgroundCheckpoint<Request> {
    pub plan: SandboxBackgroundCheckpointPlan<Request>,
    pub progress: SandboxBackgroundCheckpointProgress,
    pub started_at: String,
    pub work: BackgroundCheckpointWork,
}

/// Preserve the original optional background checkpoint and every retained observation.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures background_checkpoint_record_rule(current, next, equal)))]
pub fn background_checkpoint_preserved<Request: RetainedHomeRequest>(
    current: Option<&SandboxBackgroundCheckpoint<Request>>,
    next: Option<&SandboxBackgroundCheckpoint<Request>>,
) -> bool {
    match (current, next) {
        (None, None) => true,
        (Some(current), Some(next)) => {
            same_background_checkpoint_plan(&current.plan, &next.plan)
                && same_background_checkpoint_progress(&current.progress, &next.progress)
                && same_background_checkpoint_work(&current.work, &next.work)
                && current.started_at.as_str() == next.started_at.as_str()
        }
        _ => false,
    }
}
