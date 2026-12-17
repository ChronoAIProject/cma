//! The Create rollback commit entry point. Tests record the exact inputs of
//! each applied commit so they can replay the identical publication.
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceProof, RollbackCause,
};
use crate::sandbox::worker::native_create::CreateRollbackReceipt;
use crate::store::sandbox_mongo::MongoSandboxStore;
use layer2_core::sandbox::SandboxStoreError;

impl MongoSandboxStore {
    /// Commit rollback only after a qualified provider absence proof.
    pub(crate) async fn commit_create_rollback(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        cause: RollbackCause,
        receipt: CreateRollbackReceipt,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        #[cfg(test)]
        let entry = crate::sandbox::worker::native_create::CommittedCreateRollback {
            ctx: ctx.clone(),
            proof: proof.clone(),
            cause,
            receipt: receipt.clone(),
            at: at.to_owned(),
        };
        let result = self
            .commit_create_rollback_once(ctx, proof, cause, receipt, at)
            .await;
        #[cfg(test)]
        if matches!(result, Ok(Confirmed::Applied(()))) {
            entry.applied();
        }
        result
    }
}
