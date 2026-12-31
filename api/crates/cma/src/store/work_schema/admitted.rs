//! Bind due Sandbox work and Active receiver grants to the application's ages, readers and collections.
use super::*;
use crate::sandbox::worker::{
    credential_rotation::HISTORICAL_CREDENTIAL_WIRE_FENCE, CREDENTIAL_EXPIRY_MARGIN,
    CREDENTIAL_ROTATION_AGE,
};
use crate::store::MongoSandboxStore;
use cma_core_store::work_schema::active_receiver::ReceiverSettings;
use cma_core_store::work_schema::active_receiver_renewal::ActiveCredentialReceiverGrant;
use layer2_core::agent_ownership::{DuePage, ScopedCursor, WorkScope};
use layer2_core::SandboxId;

mod retirement;
pub(crate) use cma_core_store::work_schema::active_receiver::{ActiveReceiverPurpose, DueKey};
pub(in crate::store) use retirement::{RetirementPage, SealedRetirement};

const SETTINGS: ReceiverSettings = ReceiverSettings {
    rotation_age: CREDENTIAL_ROTATION_AGE,
    expiry_margin: CREDENTIAL_EXPIRY_MARGIN,
    unnumbered_fence: HISTORICAL_CREDENTIAL_WIRE_FENCE,
    exclude_quarantined: super::super::sandbox_quarantine::exclude,
    read_sandbox: super::super::sandboxes::read_sandbox,
};

impl MongoSandboxStore {
    pub(crate) async fn due_sandbox_operations(
        &self,
        scope: &WorkScope<'_>,
        now_ms: i64,
        after: Option<&ScopedCursor<DueKey>>,
        limit: u16,
    ) -> Result<DuePage<SandboxId, DueKey>, SandboxStoreError> {
        let terminated =
            crate::store::sandbox_transactions::MongoSandboxPhases::terminated_candidate_owners(
                self, scope, now_ms,
            );
        self.core()
            .due_sandbox_operations(scope, now_ms, after, limit, terminated)
            .await
    }

    pub(crate) async fn due_credential_deliveries(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&SandboxId>,
        limit: u16,
    ) -> Result<Vec<(Sandbox, u64)>, SandboxStoreError> {
        self.core()
            .due_credential_deliveries(scope, after, limit, &SETTINGS)
            .await
    }

    pub(crate) async fn reserve_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        observed_epoch: u64,
        purpose: ActiveReceiverPurpose,
    ) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError> {
        self.core()
            .reserve_active_credential_receiver(scope, sandbox, observed_epoch, purpose, &SETTINGS)
            .await
    }

    pub(crate) async fn renew_active_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        epoch: u64,
        purpose: ActiveReceiverPurpose,
    ) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError> {
        self.core()
            .renew_active_receiver(scope, sandbox, epoch, purpose, &SETTINGS)
            .await
    }

    pub(crate) async fn read_active_credential_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
        epoch: u64,
        purpose: ActiveReceiverPurpose,
    ) -> Result<Option<ActiveCredentialReceiverGrant>, SandboxStoreError> {
        self.core()
            .read_active_credential_receiver(scope, sandbox, epoch, purpose, &SETTINGS)
            .await
    }

    pub(crate) async fn active_receiver_epoch(
        &self,
        sandbox: &SandboxId,
    ) -> Result<u64, SandboxStoreError> {
        self.core().active_receiver_epoch(sandbox).await
    }
}
