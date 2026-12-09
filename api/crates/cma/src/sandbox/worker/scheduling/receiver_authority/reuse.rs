use std::time::Duration;

use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::RuntimeHandle;
use tokio::time::Instant;

use super::{
    persisted_sandbox_status, Confirmed, MongoSandboxStore, OperationContext, ReceiverScope,
};
use crate::agent_manager::takeover::ConfirmedSandboxReceiver;
use layer2_core::sandbox::store::SandboxStoreError;

const INITIAL_RECEIVER_HEADROOM: Duration = Duration::from_millis(250);
const RENEWAL_GRANT_MIN_REMAINING: Duration =
    Duration::from_millis(layer3_adapter::owner_protocol::SANDBOX_RECEIVER_LEASE_MS + 1_000);

pub(super) async fn resolve_server_clock(
    store: &MongoSandboxStore,
    status: &'static str,
    clock: &mut Option<(i64, Instant)>,
) -> Result<(i64, Instant), SandboxStoreError> {
    if let Some(sampled) = *clock {
        return Ok(sampled);
    }
    let sampled_at = Instant::now();
    let now_ms = store.sandbox_phases(status).server_time_ms().await?;
    *clock = Some((now_ms, sampled_at));
    Ok((now_ms, sampled_at))
}

impl ReceiverScope {
    pub(super) async fn ensure_renewal_placement(&self, previous: Instant) -> Option<Instant> {
        if Instant::now() >= previous {
            return None;
        }
        let until = self.placement_deadline()?;
        if until.saturating_duration_since(Instant::now()) < RENEWAL_GRANT_MIN_REMAINING {
            self.routing
                .refresh_placement_view(RENEWAL_GRANT_MIN_REMAINING)
                .await;
            return self
                .placement_deadline()
                .filter(|_| Instant::now() < previous);
        }
        Some(until)
    }

    pub(super) async fn refresh_renewal_grant(&self, committed: &OperationContext) {
        if let Ok(status) = persisted_sandbox_status(committed.lease.op_kind) {
            let phases = self.store.sandbox_phases(status.as_str());
            let _ = phases.renew_owned_operation_lease(committed).await;
        }
        if self.placement_deadline().is_some_and(|until| {
            until.saturating_duration_since(Instant::now()) < RENEWAL_GRANT_MIN_REMAINING
        }) {
            self.routing
                .refresh_placement_view(RENEWAL_GRANT_MIN_REMAINING)
                .await;
        }
    }

    pub(super) async fn take_initial_receiver(
        &self,
        committed: &OperationContext,
        handle: &RuntimeHandle,
        identity: &RuntimeIdentity,
    ) -> Result<Option<ConfirmedSandboxReceiver>, SandboxStoreError> {
        let candidate = {
            let mut slot = self.initial_receiver.lock().unwrap();
            let reusable = slot.as_ref().is_some_and(|receiver| {
                committed.owner_epoch == self.claim.owner_epoch
                    && committed.sandbox_id == self.candidate.id
                    && committed.lease.owner_member == receiver.acknowledgement.owner.instance_id
                    && receiver.acknowledgement.owner.epoch == committed.owner_epoch
                    && receiver.handle == *handle
                    && receiver.acknowledgement.owner.runtime == *identity
                    && Instant::now() + INITIAL_RECEIVER_HEADROOM < receiver.valid_until
            });
            reusable.then(|| slot.take()).flatten()
        };
        let Some(receiver) = candidate else {
            return Ok(None);
        };
        let phases = self
            .store
            .sandbox_phases(persisted_sandbox_status(committed.lease.op_kind)?.as_str());
        let valid = matches!(
            phases.confirm_claim(committed).await?,
            Confirmed::Applied(()) | Confirmed::Replayed(())
        ) && self.accepts_placement()
            && Instant::now() < receiver.valid_until;
        Ok(valid.then_some(receiver))
    }
}
