#[cfg(test)]
use cma_sandbox_domain::checkpoint_capture_records::CheckpointCaptureWork;

#[cfg(test)]
use super::{Sandbox, SandboxCheckpointPublication, SandboxCheckpointRef, SandboxModelError, SandboxStatus};
pub use cma_sandbox_domain::sandbox::checkpoint_capture::*;

#[cfg(test)]
/// Reconstruct a row written before online capture admission was retired.
pub(super) fn seed_historical_capture(value: &mut Sandbox, at: &str) {
    assert!(value.lifecycle.checkpoint_capture.is_none());
    value.lifecycle.checkpoint_capture = Some(SandboxCheckpointCapture {
        capture_id: "a".repeat(64),
        started_at: at.into(),
        runtime: value.runtime.clone().unwrap(),
        checkpoint_epoch: value.next_checkpoint_epoch().unwrap(),
        phase: SandboxCheckpointCapturePhase::Capture,
        work: CheckpointCaptureWork {
            ready_at: at.into(),
            next_fence: 1,
            attempts: 0,
            lease: None,
        },
    });
    value.revision += 1;
    value.updated_at = at.into();
    value.validate().unwrap();
}

#[cfg(test)]
#[path = "checkpoint_capture_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "checkpoint_capture_cooldown_tests.rs"]
mod cooldown_tests;
