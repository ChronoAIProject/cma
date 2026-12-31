//! Bind live Active receiver renewal to the existing snapshot and majority read.

use super::*;
use cma_core_store::work_schema::active_receiver_renewal;

impl MongoSandboxStore {
    pub(crate) async fn renew_active_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        epoch: u64,
        purpose: ActiveReceiverPurpose,
    ) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError> {
        let filter = live_receiver_filter(scope, sandbox, epoch, purpose)?;
        active_receiver_renewal::renew_active_receiver(&self.sandboxes, filter, epoch, || {
            self.read_active_credential_receiver(scope, sandbox, epoch, purpose)
        })
        .await
    }
}

pub(super) fn live_receiver_filter(
    scope: &WorkScope<'_>,
    sandbox: &Sandbox,
    epoch: u64,
    purpose: ActiveReceiverPurpose,
) -> Result<Option<Document>, SandboxStoreError> {
    active_receiver_renewal::live_receiver_filter(
        active_receiver_snapshot(scope, sandbox, purpose)?,
        scope.member_instance_id,
        epoch,
        purpose == ActiveReceiverPurpose::CredentialDelivery,
    )
}
