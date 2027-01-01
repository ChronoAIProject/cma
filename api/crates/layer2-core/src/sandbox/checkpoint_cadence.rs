//! Sandbox scheduling around the retained checkpoint record.

use cma_types::seconds_from_rfc3339;

use super::{Sandbox, SandboxStatus};

pub use cma_sandbox_domain::checkpoint::{
    SandboxCheckpointConversation, SandboxCheckpointConversationRef, SandboxCheckpointHistory,
    SandboxCheckpointPublication, SandboxCheckpointRef, MAX_SANDBOX_CONVERSATION_SNAPSHOT_BYTES,
};

pub const SANDBOX_CHECKPOINT_INTERVAL_SECONDS: u64 =
    crate::platform::DEFAULT_CHECKPOINT_INTERVAL_SECONDS;

/// Periodic captures age from the later of the last snapshot and runtime binding.
pub fn sandbox_checkpoint_due(sandbox: &Sandbox, now: &str) -> bool {
    sandbox_checkpoint_due_with_interval(sandbox, now, SANDBOX_CHECKPOINT_INTERVAL_SECONDS)
}

pub fn sandbox_checkpoint_due_with_interval(
    sandbox: &Sandbox,
    now: &str,
    interval_seconds: u64,
) -> bool {
    let Some(now_seconds) = seconds_from_rfc3339(now) else {
        return false;
    };
    if !(60..=86_400).contains(&interval_seconds)
        || sandbox.status != SandboxStatus::Active
        || sandbox.runtime.is_none()
        || !sandbox.checkpoint_capture_cooldown_elapsed(now)
    {
        return false;
    }
    let Some(bound_at) = sandbox
        .runtime
        .as_ref()
        .and_then(|runtime| seconds_from_rfc3339(&runtime.bound_at))
    else {
        return false;
    };
    let baseline = match sandbox.lifecycle.checkpoints.latest.as_ref() {
        Some(checkpoint) if checkpoint.validate().is_ok() => {
            let Some(sealed_at) = seconds_from_rfc3339(&checkpoint.sealed_at) else {
                return false;
            };
            bound_at.max(sealed_at)
        }
        Some(_) => return false,
        None => bound_at,
    };
    baseline
        .checked_add(interval_seconds)
        .is_some_and(|due| now_seconds >= due)
}
