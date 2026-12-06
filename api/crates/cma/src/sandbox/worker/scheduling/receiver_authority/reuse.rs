use std::time::Duration;

use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::RuntimeHandle;
use tokio::time::Instant;

use super::{persisted_sandbox_status, Confirmed, OperationContext, ReceiverScope};
use crate::agent_manager::takeover::ConfirmedSandboxReceiver;
use layer2_core::sandbox::store::SandboxStoreError;

const INITIAL_RECEIVER_HEADROOM: Duration = Duration::from_millis(250);

impl ReceiverScope {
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
