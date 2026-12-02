use crate::sandbox::checkpoint_capture::{
    CheckpointCaptureAuthority, CheckpointCaptureWork, SandboxCheckpointCapture,
    SandboxCheckpointCapturePhase,
};
use crate::SandboxId;
use sha2::{Digest, Sha256};

use super::{InMemorySandboxStore, Sandbox, SandboxStoreError};

impl InMemorySandboxStore {
    /// Add predecessor checkpoint writer debt before inserting a Sandbox fixture.
    pub fn seed_historical_checkpoint_capture_fixture(
        sandbox: &mut Sandbox,
        at: &str,
    ) -> Result<(), SandboxStoreError> {
        if sandbox.revision != 1 {
            return Err(SandboxStoreError::Conflict);
        }
        *sandbox = with_historical_capture(sandbox, at, sandbox.revision)?;
        Ok(())
    }

    /// Restore predecessor checkpoint writer debt on a stored Sandbox fixture.
    pub fn seed_existing_historical_checkpoint_capture_fixture(
        &self,
        id: &SandboxId,
        at: &str,
    ) -> Result<Sandbox, SandboxStoreError> {
        let mut state = self.lock();
        let current = state
            .sandboxes
            .get_mut(id)
            .ok_or(SandboxStoreError::NotFound)?;
        let revision = current
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let seeded = with_historical_capture(current, at, revision)?;
        *current = seeded.clone();
        Ok(seeded)
    }
}

fn with_historical_capture(
    sandbox: &Sandbox,
    at: &str,
    revision: u64,
) -> Result<Sandbox, SandboxStoreError> {
    if sandbox.lifecycle.checkpoint_capture.is_some() {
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
    seeded.revision = revision;
    seeded.updated_at = at.into();
    seeded.validate().map_err(corrupt)?;
    Ok(seeded)
}

fn corrupt(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}

#[cfg(test)]
mod tests {
    use crate::sandbox::{
        lifecycle_test_support::{sandbox, NOW},
        store::{
            SandboxLifecycleAgentScope, SandboxLifecycleExecutionStore, SandboxLifecycleMutation,
            SandboxMutationGuard, SandboxStore,
        },
    };

    use super::*;

    #[tokio::test]
    async fn existing_row_checkpoint_fixture_can_settle_the_original_writer_hold() {
        const FIXTURE_AT: &str = "2026-09-05T00:31:00Z";
        const EXPIRES: &str = "2026-09-05T00:36:00Z";
        const HOLDER: &str = "checkpoint-fixture-worker";

        let store = InMemorySandboxStore::default();
        let mut parent = sandbox();
        parent.revision = 1;
        parent.runtime.as_mut().unwrap().provision_generation = Some(1);
        parent.lifecycle.runtime_generation_high_water = 1;
        let id = parent.id.clone();
        assert_eq!(
            store.seed_existing_historical_checkpoint_capture_fixture(&id, FIXTURE_AT),
            Err(SandboxStoreError::NotFound)
        );
        store.create_sandbox(parent.clone()).await.unwrap();
        assert!(matches!(
            store.seed_existing_historical_checkpoint_capture_fixture(&id, "invalid"),
            Err(SandboxStoreError::Corrupt(_))
        ));
        assert_eq!(store.get_sandbox(&id).await.unwrap(), Some(parent.clone()));

        let seeded = store
            .seed_existing_historical_checkpoint_capture_fixture(&id, FIXTURE_AT)
            .unwrap();
        let mut expected = parent.clone();
        InMemorySandboxStore::seed_historical_checkpoint_capture_fixture(&mut expected, FIXTURE_AT)
            .unwrap();
        expected.revision += 1;
        assert_eq!(seeded, expected);
        assert_eq!(
            store.seed_existing_historical_checkpoint_capture_fixture(&id, NOW),
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(store.get_sandbox(&id).await.unwrap(), Some(seeded.clone()));
        let authority = &seeded
            .lifecycle
            .checkpoint_capture
            .as_ref()
            .unwrap()
            .authority;

        let mut claimed = seeded.clone();
        claimed
            .claim_checkpoint_capture(HOLDER.into(), FIXTURE_AT.into(), EXPIRES.into())
            .unwrap();
        commit_capture(&store, &seeded, &claimed).await;
        let mut resume = claimed.clone();
        resume
            .require_checkpoint_writer_resume(HOLDER, 1, FIXTURE_AT.into())
            .unwrap();
        commit_capture(&store, &claimed, &resume).await;
        assert_eq!(
            &resume
                .lifecycle
                .checkpoint_capture
                .as_ref()
                .unwrap()
                .authority,
            authority
        );

        let mut reclaimed = resume.clone();
        reclaimed
            .claim_checkpoint_capture(HOLDER.into(), FIXTURE_AT.into(), EXPIRES.into())
            .unwrap();
        commit_capture(&store, &resume, &reclaimed).await;
        let mut settled = reclaimed.clone();
        assert!(settled
            .complete_checkpoint_writer_resume(HOLDER, 1, FIXTURE_AT.into())
            .is_err());
        assert_eq!(settled, reclaimed);
        settled
            .complete_checkpoint_writer_resume(HOLDER, 2, FIXTURE_AT.into())
            .unwrap();
        commit_capture(&store, &reclaimed, &settled).await;
        assert!(settled.lifecycle.checkpoint_capture.is_none());
        assert_eq!(store.get_sandbox(&id).await.unwrap(), Some(settled));
    }

    async fn commit_capture(store: &InMemorySandboxStore, current: &Sandbox, next: &Sandbox) {
        store
            .commit_sandbox_lifecycle(SandboxLifecycleMutation {
                guard: SandboxMutationGuard::capture(current),
                sandbox: next.clone(),
                agents: Vec::new(),
                agent_scope: SandboxLifecycleAgentScope::Touched,
                appended_at: next.updated_at.clone(),
                events: Vec::new(),
            })
            .await
            .unwrap();
    }
}
