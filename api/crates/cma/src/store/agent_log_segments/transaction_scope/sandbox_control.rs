use super::TransactionScope;
use crate::store::{resource_access, sandbox_controls::ApplyError, MongoSandboxStore};
use layer2_core::sandbox::control::{
    SandboxControlAuthorization, SandboxControlError, SandboxControlRecord,
};
use layer2_core::sandbox::Sandbox;

/// The lineage fence of a Sandbox control.
pub(in crate::store) trait SandboxControlScope {
    async fn pending_legacy_reuse(
        &mut self,
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
    ) -> Result<bool, mongodb::error::Error>;

    async fn fence_sandbox_control(
        &mut self,
        store: &MongoSandboxStore,
        record: &SandboxControlRecord,
        proof: &SandboxControlAuthorization,
    ) -> Result<Sandbox, ApplyError>;
}

impl SandboxControlScope for TransactionScope<'_> {
    async fn pending_legacy_reuse(
        &mut self,
        store: &MongoSandboxStore,
        sandbox: &Sandbox,
    ) -> Result<bool, mongodb::error::Error> {
        store
            .core()
            .pending_legacy_reuse(&sandbox.id, self.session())
            .await
    }

    async fn fence_sandbox_control(
        &mut self,
        store: &MongoSandboxStore,
        record: &SandboxControlRecord,
        proof: &SandboxControlAuthorization,
    ) -> Result<Sandbox, ApplyError> {
        if proof.envelope() != &record.envelope {
            return Err(SandboxControlError::Conflict.into());
        }
        let snapshot = resource_access::read_execution_snapshot(
            store,
            &record.envelope.target(),
            self.session(),
        )
        .await?;
        proof
            .validate_snapshot(&snapshot)
            .map_err(|_| SandboxControlError::Conflict)?;
        resource_access::fence_lineage(store, &snapshot, self.session()).await?;
        Ok(snapshot.lineage.sandbox)
    }
}
