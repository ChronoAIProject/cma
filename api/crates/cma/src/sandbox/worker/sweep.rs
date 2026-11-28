use super::*;
use crate::sandbox::sweep_failure::{observe_store, SweepStoreError};

const WORK_BATCH_SIZE: u16 = 50;

impl SandboxWorker {
    #[cfg(test)]
    pub(in crate::sandbox) async fn run_due(
        &self,
        now: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        self.run_due_observed(now)
            .await
            .map_err(SweepStoreError::into_store_error)
    }

    pub(in crate::sandbox) async fn run_due_observed(
        &self,
        now: SystemTime,
    ) -> Result<usize, SweepStoreError> {
        let started = tokio::time::Instant::now();
        let stamp = rfc3339_at(now);
        let due = self
            .dependencies
            .store
            .due_sandbox_work(&stamp, WORK_BATCH_SIZE)
            .await
            .map_err(|error| SweepStoreError::new(Phase::Scan, Reason::Other, error))?;
        let mut completed = 0;
        let mut first_error = None;
        for id in due {
            let at = if self.config.renewable_work {
                now + started.elapsed()
            } else {
                now
            };
            match self.run_scheduled(&id, at).await {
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
    #[cfg(test)]
    pub fn run_one(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Pin<Box<dyn Future<Output = Result<bool, SandboxStoreError>> + Send + '_>> {
        let id = id.clone();
        Box::pin(async move {
            self.run_one_inner(&id, now)
                .await
                .map_err(SweepStoreError::into_store_error)
        })
    }

    pub(super) async fn run_one_inner(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Result<bool, SweepStoreError> {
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
            .map_err(|_| SweepStoreError::acquire_timeout())?
        } else {
            claiming_work.await
        }
        .map_err(|error| SweepStoreError::new(Phase::Claim, Reason::Other, error))?;
        let Some(sandbox) = granted else {
            return Ok(false);
        };
        #[cfg(test)]
        diagnostics::executing();
        if self.config.renewable_work || sandbox.work.authority_protocol.is_some() {
            return Box::pin(observe_store(
                Phase::Execute,
                self.run_renewable(sandbox, now, claiming),
            ))
            .await;
        }
        let claim_ms = claiming.elapsed().as_millis() as u64;
        observe_store(
            Phase::Execute,
            layer2_core::agent_ownership::transport_observation_scope(Box::pin(
                self.run_claimed(sandbox, now, claim_ms),
            )),
        )
        .await
    }

    async fn run_scheduled(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Result<bool, SweepStoreError> {
        let started = tokio::time::Instant::now();
        let progressed = Box::pin(self.run_one_inner(id, now)).await?;
        if !progressed {
            return Ok(false);
        }
        // Follow committed local progress without waiting for another sweep.
        // Every effect still requires a fresh store-issued lease and fence.
        for _ in 0..16 {
            let Some(sandbox) = self
                .dependencies
                .store
                .get_sandbox(id)
                .await
                .map_err(|error| SweepStoreError::new(Phase::FollowupRead, Reason::Other, error))?
            else {
                break;
            };
            if !scheduling::can_follow(&sandbox)
                || sandbox.work.attempts != 0
                || !sandbox.work.is_due(&rfc3339_at(now + started.elapsed()))
            {
                break;
            }
            if !Box::pin(self.run_one_inner(id, now + started.elapsed())).await? {
                break;
            }
        }
        Ok(true)
    }
}
