//! Successful local joins and receiver revocation precede durable release.
use super::*;
use cma_operation_runner::receiver::{drain_failure_phase, drain_revocation, DrainRevocation};
use futures_util::{stream, StreamExt};
use layer2_core::agent_ownership::{Authority, OwnershipError};
use std::future::Future;

#[derive(Debug)]
pub(crate) struct HandoffFailure {
    phase: &'static str,
    error: OwnershipError,
}

// formal: blocked — Await receiver and coordinator ports, and execute the runner's retry and failure attribution. | drain_retries_an_unconfirmed_receiver_and_waits_for_its_acknowledgement
pub(crate) async fn handoff<F: Future<Output = Result<(), OwnershipError>>>(
    coordinator: &OwnershipCoordinator,
    authority: &Arc<Authority>,
    until: Instant,
    mut revoke: impl FnMut() -> F,
) -> Result<(), HandoffFailure> {
    let mut receivers_settled = false;
    let result = coordinator
        .handoff_during_drain(
            authority,
            async {
                // Revoke carries the exact owner token. A retry after an
                // unconfirmed result revisits only unsettled receivers.
                match drain_revocation(revoke().await) {
                    DrainRevocation::Confirmed => {}
                    DrainRevocation::Retry => revoke().await?,
                    DrainRevocation::Refused(error) => return Err(error),
                }
                receivers_settled = true;
                Ok(())
            },
            until,
        )
        .await;
    if result.is_ok() && receivers_settled {
        let correlation = authority.receiver_correlation();
        tracing::info!(parent: None, stage = "durable_release", outcome = "released",
            agent_sha256 = %correlation.agent_sha256, instance_sha256 = %correlation.instance_sha256,
            epoch = authority.token.epoch, "Agent Manager drain handoff confirmed");
    }
    result.map_err(|error| {
        let failure = HandoffFailure {
            phase: drain_failure_phase(receivers_settled),
            error,
        };
        authority.log_receiver_handoff_failure(
            failure.phase,
            &failure.error,
            "Agent Manager drain handoff failed",
        );
        failure
    })
}

impl AgentManager {
    pub(crate) fn stop_admission(&self) {
        self.serving.store(false, Ordering::Release);
        self.coordinator.stop_admission();
        if let Some(lifecycle) = self.lifecycle.get() {
            lifecycle.close();
        }
    }

    pub async fn drain(&self) -> Result<(), String> {
        self.drain_contained(
            DrainCause::PreStop,
            Instant::now() + Duration::from_secs(23),
        )
        .await
    }

    pub(super) async fn drain_inner(&self, until: Instant) -> Result<(), String> {
        let mut drained = self.drain.lock().await;
        if *drained {
            return Ok(());
        }
        let custody = self.coordinator.quiesce_drain(until).await;
        let owned = self.coordinator.owned().await;
        for authority in &owned {
            authority.revoke();
        }
        self.lifecycle
            .get()
            .ok_or("Agent Manager lifecycle drain is missing")?
            .drain(Duration::from_secs(5).min(until.saturating_duration_since(Instant::now())))
            .await
            .map_err(|error| error.to_string())?;
        let results = stream::iter(owned.into_iter().map(|authority| async move {
            self.registry.detach_owner(&authority.token);
            handoff(&self.coordinator, &authority, until, || {
                authority.settle_transports_for_shutdown(self.coordinator.pause_lookup())
            })
            .await
        }))
        .buffer_unordered(4)
        .collect::<Vec<_>>()
        .await;
        if results.iter().any(Result::is_err) {
            return Err("Agent Manager receiver drain was not confirmed".into());
        }
        custody.map_err(|_| "Agent Manager lease operation drain was not confirmed")?;
        *drained = true;
        Ok(())
    }
}

#[cfg(test)]
#[path = "drain_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[tokio::test]
#[ignore = "helper invoked only by sigterm_publishes_draining_before_handoff_and_exits_within_25s"]
async fn drain_sigterm_child() {
    super::drain_contained_mongo_tests::run_sigterm_child().await;
}
