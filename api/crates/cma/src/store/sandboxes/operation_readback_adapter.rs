use crate::sandbox::worker::{
    execution::persisted_sandbox_status, fenced_timeout::OperationContext,
};
use crate::store::{
    receiver_incarnation::read_epoch,
    sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore},
    work_schema::sandbox_phase_filter,
};
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, options::ReadConcern, ClientSession};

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
        let at = session
            .operation_time()
            .ok_or_else(|| unavailable(&error))?;
        let collection = self.sandboxes.clone();
        let client = self.client.clone();
        let receipt = wait_for_reconciliation("Sandbox lifecycle commit", async move {
            let mut readback = client.start_session().await?;
            readback.advance_operation_time(at);
            collection
                .find_one(predicate)
                .read_concern(ReadConcern::majority())
                .session(&mut readback)
                .await
        })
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
            .receiver_operation_observation(
                expected,
                sandbox_phase_filter,
                read_epoch,
                persisted_sandbox_status,
            )
            .await
    }
}
