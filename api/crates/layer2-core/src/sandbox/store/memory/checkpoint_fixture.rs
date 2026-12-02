use crate::sandbox::checkpoint_capture::{
    CheckpointCaptureAuthority, CheckpointCaptureWork, SandboxCheckpointCapture,
    SandboxCheckpointCapturePhase,
};
use sha2::{Digest, Sha256};

use super::{InMemorySandboxStore, Sandbox, SandboxStoreError};

impl InMemorySandboxStore {
    /// Add predecessor checkpoint writer debt before inserting a Sandbox fixture.
    pub fn seed_historical_checkpoint_capture_fixture(
        sandbox: &mut Sandbox,
        at: &str,
    ) -> Result<(), SandboxStoreError> {
        if sandbox.revision != 1 || sandbox.lifecycle.checkpoint_capture.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        let runtime = sandbox.runtime.clone().ok_or(SandboxStoreError::Conflict)?;
        let checkpoint_epoch = sandbox.next_checkpoint_epoch().map_err(corrupt)?;
        let generation = sandbox.lifecycle.next_authority;
        let operation_id = format!("sandbox-lifecycle-v1:{}:{generation}", sandbox.id);
        let writer_resume_token = format!("{:x}", Sha256::digest(operation_id.as_bytes()));
        let mut seeded = sandbox.clone();
        seeded.lifecycle.next_authority = generation
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        seeded.lifecycle.checkpoint_capture = Some(SandboxCheckpointCapture {
            authority: CheckpointCaptureAuthority {
                operation_id,
                generation,
                requested_at: at.into(),
                writer_resume_token: Some(writer_resume_token),
                writer_resume_generation: 0,
            },
            runtime,
            checkpoint_epoch,
            phase: SandboxCheckpointCapturePhase::Capture,
            work: CheckpointCaptureWork {
                ready_at: at.into(),
                next_fence: 1,
                attempts: 0,
                lease: None,
            },
        });
        seeded.updated_at = at.into();
        seeded.validate().map_err(corrupt)?;
        *sandbox = seeded;
        Ok(())
    }
}

fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}
