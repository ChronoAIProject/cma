//! Ordinary-work fixture entry points and their test diagnostics.

use super::{support::credential_failure, *};
use crate::sandbox::lifecycle_failure::{LifecycleAttempt, LifecycleTaskFailure, Origin, Phase};
use layer2_core::sandbox::{SandboxEventKind, SandboxStatus};
use std::cell::Cell;

tokio::task_local! { static ORIGIN: Cell<Origin>; }

fn executing() {
    // Execution includes protected authority renewal; do not infer a finer cause.
    let _ = ORIGIN.try_with(|origin| origin.set(Origin::Execute));
}

impl SandboxWorker {
    pub(in crate::sandbox) fn run_one_diagnostic(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<bool, LifecycleTaskFailure>> + Send + '_>> {
        let id = id.clone();
        Box::pin(async move {
            let attempt = LifecycleAttempt::new(Phase::Execution, None);
            ORIGIN
                .scope(Cell::new(Origin::Claim), async {
                    self.run_one_inner(&id, now)
                        .await
                        .map_err(|error| attempt.store(ORIGIN.with(Cell::get), error))
                })
                .await
        })
    }
}

impl SandboxWorker {
    pub(crate) async fn run_due(&self, now: SystemTime) -> Result<usize, SandboxStoreError> {
        let started = tokio::time::Instant::now();
        let stamp = rfc3339_at(now);
        let due = self
            .dependencies
            .store
            .due_sandbox_work(&stamp, WORK_BATCH_SIZE)
            .await?;
        let mut completed = 0;
        let mut first_error = None;
        for id in due {
            match self.run_scheduled(&id, now + started.elapsed()).await {
                Ok(true) => completed += 1,
                Ok(false) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(completed), Err)
    }

    /// Run one claimed item behind a boxed boundary so callers do not inherit
    /// the full execution and renewal state-machine stack frame.
    pub(crate) fn run_one(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<bool, SandboxStoreError>> + Send + '_>> {
        let id = id.clone();
        Box::pin(async move { self.run_one_inner(&id, now).await })
    }

    async fn run_one_inner(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let claiming = tokio::time::Instant::now();
        let now_stamp = rfc3339_at(now);
        let lease_expires = rfc3339_at(now + self.config.lease_duration);
        let claiming_work = self.dependencies.store.claim_sandbox_work(
            id,
            &self.config.holder,
            now_stamp,
            lease_expires,
        );
        let granted = if self.config.renewable_work {
            tokio::time::timeout(
                Duration::from_secs(layer2_core::sandbox::store::WORK_RENEW_SECONDS),
                claiming_work,
            )
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("work acquisition acknowledgement timed out".into())
            })??
        } else {
            claiming_work.await?
        };
        let Some(sandbox) = granted else {
            return Ok(false);
        };
        executing();
        if self.config.renewable_work || sandbox.work.authority_protocol.is_some() {
            return Box::pin(self.run_renewable(sandbox, now, claiming)).await;
        }
        let claim_ms = claiming.elapsed().as_millis() as u64;
        layer2_core::agent_ownership::transport_observation_scope(Box::pin(
            self.run_claimed(sandbox, now, claim_ms),
        ))
        .await
    }
}

impl SandboxWorker {
    pub(super) async fn begin_rotation(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        if !sandbox.credential.source.is_managed() {
            return self.activate(sandbox, now).await;
        }
        self.advance_status(
            sandbox,
            SandboxStatus::CredentialRotating,
            SandboxWorkStep::MintRotatedCredential,
            now,
        )
        .await
    }

    pub(super) async fn revoke_rotated(
        &self,
        mut sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        let Some(debt) = sandbox.credential.revoke_debt.first().cloned() else {
            return self
                .advance(
                    sandbox,
                    SandboxWorkStep::FinishCredentialRotation,
                    now,
                    SandboxEventKind::WorkStepCompleted {
                        step: SandboxWorkStep::RevokeRotatedCredential,
                    },
                )
                .await;
        };
        match self
            .dependencies
            .credentials
            .revoke(&sandbox, &debt.provider_key_id)
            .await
        {
            Ok(()) => {
                if let Err(error) = self
                    .dependencies
                    .credentials
                    .forget_provider(&sandbox.id, &debt.provider_key_id)
                    .await
                {
                    return self
                        .retry_failure(sandbox, credential_failure(error), now)
                        .await;
                }
                sandbox.credential.revoke_debt.remove(0);
                let next = if sandbox.credential.revoke_debt.is_empty() {
                    SandboxWorkStep::FinishCredentialRotation
                } else {
                    SandboxWorkStep::RevokeRotatedCredential
                };
                self.advance(
                    sandbox,
                    next,
                    now,
                    SandboxEventKind::WorkStepCompleted {
                        step: SandboxWorkStep::RevokeRotatedCredential,
                    },
                )
                .await
            }
            Err(error) => {
                self.retry_failure(sandbox, credential_failure(error), now)
                    .await
            }
        }
    }

    pub(super) async fn finish_rotation(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.activate(sandbox, now).await
    }
}
