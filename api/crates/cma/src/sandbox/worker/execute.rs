use std::time::Duration;

use super::{
    execution::{persisted_sandbox_status, SandboxOperationDispatcher, SandboxOperationEffects},
    fenced_timeout::{Confirmed, ExecError, OperationContext, Outcome},
    SandboxWorker,
};
use crate::store::MongoSandboxStore;

impl SandboxWorker {
    /// Execute a persisted claim after scoped acquisition and confirmed receiver custody.
    pub(crate) async fn execute_admitted<E: SandboxOperationEffects>(
        &self,
        store: &MongoSandboxStore,
        claimed: &OperationContext,
        effects: &E,
    ) -> Result<Outcome, ExecError> {
        if claimed.lease.owner_member != self.config.holder {
            return Ok(Outcome::Superseded);
        }
        let status = persisted_sandbox_status(claimed.lease.op_kind)?;
        let phases = store.sandbox_phases(status.as_str());
        match phases.confirm_claim(claimed).await? {
            Confirmed::Applied(()) | Confirmed::Replayed(()) => {}
            Confirmed::StaleFence => return Ok(Outcome::StaleFence),
            Confirmed::Superseded => return Ok(Outcome::Superseded),
        }
        let mut current = claimed.clone();
        let server_now = phases.server_time_ms().await?;
        let started = tokio::time::Instant::now();
        if current.lease.lease_until_ms.saturating_sub(server_now) <= 3_000 {
            // A short pending R2 observation can yield before the periodic
            // heartbeat. Refresh a lease that would expire before the next sweep.
            match phases.renew_operation_lease(&current, server_now).await? {
                Confirmed::Applied(lease) | Confirmed::Replayed(lease) => current.lease = lease,
                Confirmed::StaleFence => return Ok(Outcome::StaleFence),
                Confirmed::Superseded => return Ok(Outcome::Superseded),
            }
        }
        let clock = || {
            let elapsed = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
            server_now.saturating_add(elapsed)
        };
        let attempt = crate::sandbox::lifecycle_failure::LifecycleAttempt::admitted(
            &claimed.keys(),
            claimed.attempt,
        );
        let executing = current.clone();
        let dispatcher = SandboxOperationDispatcher::new(&phases, &clock, effects);
        let mut run = Box::pin(dispatcher.run(&executing));
        let renew_after = Duration::from_secs(2);
        let result = loop {
            tokio::select! {
                completed = &mut run => break completed,
                () = tokio::time::sleep(renew_after) => {
                    let now_ms = phases.server_time_ms().await?;
                    match phases.renew_operation_lease(&current, now_ms).await? {
                        Confirmed::Applied(lease) | Confirmed::Replayed(lease) => current.lease = lease,
                        Confirmed::StaleFence => break Ok(Outcome::StaleFence),
                        Confirmed::Superseded => break Ok(Outcome::Superseded),
                    }
                }
            }
        };
        tracing::debug!(
            attempt_id = %attempt.id(),
            operation = ?claimed.lease.op_kind,
            op_fence = claimed.lease.op_fence,
            owner_epoch = claimed.owner_epoch,
            deadline_at_ms = claimed.lease.deadline_at_ms,
            dispatch_server_time_ms = server_now,
            lease_until_ms = current.lease.lease_until_ms,
            outcome = ?result.as_ref().ok(),
            "Sandbox operation dispatch completed",
        );
        result
    }
}
