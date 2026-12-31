use crate::sandbox::worker::{
    execution::persisted_sandbox_status, fenced_timeout::OperationContext,
};
use crate::store::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};
use cma_core_store::sandbox_storage::operation_readback::OperationCommitReadback;
use cma_core_store::sandbox_transactions::receiver_incarnation::read_epoch;
use futures_util::future::BoxFuture;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, ClientSession};

impl OperationCommitReadback for MongoSandboxStore {
    fn read_operation_commit<'a>(
        &'a self,
        session: &'a ClientSession,
        predicate: Document,
        error: mongodb::error::Error,
    ) -> BoxFuture<'a, Result<Document, SandboxStoreError>> {
        Box::pin(self.read_sandbox_operation_commit(session, predicate, error))
    }
}

impl MongoSandboxStore {
    /// A commit can take effect before it becomes majority-visible. Wait for a
    /// majority read at or after the operation time of the uncertain response.
    pub(in crate::store) async fn read_sandbox_operation_commit(
        &self,
        session: &ClientSession,
        predicate: Document,
        error: mongodb::error::Error,
    ) -> Result<Document, SandboxStoreError> {
        let unavailable =
            |error: &mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let reader = self
            .core()
            .operation_commit_reader(session, predicate, &error)?;
        let receipt = wait_for_reconciliation("Sandbox lifecycle commit", reader)
            .await
            .map_err(SandboxStoreError::Unavailable)?
            .map_err(|error| unavailable(&error))?;
        receipt.ok_or_else(|| unavailable(&error))
    }

    pub(crate) async fn read_admitted_sandbox_operation(
        &self,
        id: &SandboxId,
        shard_id: u16,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        self.core()
            .read_admitted_sandbox_operation(id, shard_id, read_epoch, persisted_sandbox_status)
            .await
    }

    pub(crate) async fn admitted_sandbox_operation_with_clock(
        &self,
        id: &SandboxId,
        shard_id: u16,
    ) -> Result<Option<(OperationContext, i64)>, SandboxStoreError> {
        self.core()
            .admitted_sandbox_operation_with_clock(
                id,
                shard_id,
                read_epoch,
                persisted_sandbox_status,
            )
            .await
    }

    pub(crate) async fn receiver_operation_observation(
        &self,
        expected: &OperationContext,
    ) -> Result<Option<(OperationContext, i64, Option<Document>)>, SandboxStoreError> {
        self.core()
            .receiver_operation_observation(expected, read_epoch, persisted_sandbox_status)
            .await
    }
}
