//! Definitions that move to `cma-operation-runner`.

use super::*;

#[async_trait::async_trait]
pub(crate) trait SandboxReceiverCustody: Send + Sync {
    /// Return the exact receiver after proving this live claim again following
    /// the acknowledgement, or prove that a cold Create has no dispatch.
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &fenced_timeout::OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError>;

    fn dispatch_confirmed(&self, claim: &fenced_timeout::OperationContext) {
        crate::sandbox::scoped_sandbox_effects::trace_dispatch(claim, "custody_confirmed");
    }

    /// An absent historical epoch is passed as zero. The implementation must
    /// durably establish a positive epoch before returning receiver custody.
    async fn confirm_active_credential_receiver(
        &self,
        _scope: &WorkScope<'_>,
        _sandbox: &Sandbox,
        _owner_epoch: u64,
    ) -> Result<Option<credential_rotation::CredentialReceiverProof>, SandboxStoreError> {
        Ok(None)
    }
}

/// Custody of the Sandbox receiver that Workspace mutations present. It
/// confirms the receiver with the grant its renewal must prove again, and
/// renews it at that grant while a mutation runs. Only custody that does both
/// is installed for Workspace mutations.
#[async_trait::async_trait]
pub(crate) trait WorkspaceReceiverCustody: Send + Sync {
    /// Confirm the Sandbox receiver immediately before one Workspace mutation:
    /// an Active Sandbox's independent receiver, or the receiver of the Create
    /// operation that bootstraps a Provisioning Sandbox. A runtime admits
    /// Workspace mutations only from the Sandbox owner it acknowledged.
    async fn confirm_renewable_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<RenewableSandboxReceiver>, SandboxStoreError>;

    /// Renew `receiver` at its pinned epoch before `previous`, the deadline
    /// already acknowledged, and return its new deadline. `None` when the
    /// pinned grant was not proved both before and after the confirmation.
    async fn renew_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        receiver: &RenewableSandboxReceiver,
        previous: tokio::time::Instant,
    ) -> Result<Option<tokio::time::Instant>, SandboxStoreError>;
}
