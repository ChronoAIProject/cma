//! Rollback observations for an admitted Sandbox create.

use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::SandboxStoreError;

use super::fenced_timeout::{ExecError, OperationContext, QuiescenceProof};
use super::native_create::CreateRollbackReceipt;
use super::SandboxWorker;
use crate::store::MongoSandboxStore;

impl SandboxWorker {
    /// Qualify the storage allocation after the provider has fenced compute.
    /// A lost home-prepare reply is recoverable from the original storage scope.
    pub(crate) async fn capture_create_rollback(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        proof: QuiescenceProof,
    ) -> Result<Option<(QuiescenceProof, CreateRollbackReceipt)>, ExecError> {
        if !proof.matches(ctx) {
            return Err(ExecError::MismatchedProof);
        }
        let Some((parent, home_dispatched)) = store.read_rollback_create(ctx).await? else {
            return Ok(None);
        };
        let mut observed_home = None;
        if let Some(home) = parent.lifecycle.home.as_deref().filter(|home| {
            home_dispatched
                && !home.released
                && home.native_pool.is_none()
                && home.receipt.is_none()
        }) {
            let volume = self.dependencies.adapter.home_volumes().ok_or_else(|| {
                SandboxStoreError::Unavailable("original home authority is unavailable".into())
            })?;
            if home
                .request
                .scope
                .as_ref()
                .is_none_or(|scope| !volume.accepts_scope(scope))
            {
                return Err(SandboxStoreError::Conflict.into());
            }
            let inventory = volume
                .inventory()
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            let mut matches = inventory.into_iter().filter(|attachment| {
                attachment.request.sandbox_id == home.request.sandbox_id
                    && attachment.request.volume_id == home.request.volume_id
            });
            let Some(attachment) = matches.next() else {
                return Ok(None);
            };
            if attachment.request != home.request || matches.next().is_some() {
                return Err(SandboxStoreError::Conflict.into());
            }
            attachment
                .receipt
                .validate_for(&home.request)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            observed_home = Some(attachment.receipt);
        }
        let startup = if ctx.lease.op_kind == MajorOpKind::ClaimPreparedSandbox {
            Some(store.read_rollback_startup(&parent).await?)
        } else {
            None
        };
        Ok(Some((
            proof,
            CreateRollbackReceipt {
                parent,
                startup,
                observed_home,
            },
        )))
    }
}
