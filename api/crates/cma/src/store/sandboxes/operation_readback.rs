use crate::sandbox::worker::{
    execution::persisted_sandbox_status,
    fenced_timeout::{OperationContext, OperationResource},
};
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

use crate::store::sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore};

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
        if shard_id != layer2_core::sandbox_shard_id(id.as_str()) {
            return Err(SandboxStoreError::Conflict);
        }
        let Some(row) = self
            .sandboxes
            .find_one(doc! {
                "_id": id.as_str(),
                "shard_id": i32::from(shard_id),
                "status": { "$in": ["provisioning", "pausing", "reviving", "rotating"] },
                "op_lease.phase": { "$in": ["executing", "fencing_rollback"] },
                "$or": [
                    { "op_retry_at_ms": null },
                    { "$expr": { "$lte": ["$op_retry_at_ms", { "$toLong": "$$NOW" }] } },
                ],
            })
            .read_concern(ReadConcern::majority())
            .projection(doc! {
                "status": 1,
                "op_lease": 1,
                "op_attempt": 1,
                "owner_epoch": 1,
                "runtime_generation": 1,
                "op_quiescence_target": 1,
            })
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        let invalid = || SandboxStoreError::Corrupt("invalid admitted Sandbox operation".into());
        let numeric = |field| match row.get(field) {
            Some(Bson::Int32(value)) => u64::try_from(*value).map_err(|_| invalid()),
            Some(Bson::Int64(value)) => u64::try_from(*value).map_err(|_| invalid()),
            _ => Err(invalid()),
        };
        let read_value = |field| row.get(field).cloned().ok_or_else(invalid);
        let attempt = if row.contains_key("op_attempt") {
            u32::try_from(numeric("op_attempt")?).map_err(|_| invalid())?
        } else {
            0
        };
        let lease = bson::deserialize_from_bson::<layer2_core::sandbox::lifecycle::ActiveOpLease>(
            read_value("op_lease")?,
        )
        .map_err(|_| invalid())?;
        if row.get_str("status").map_err(|_| invalid())?
            != persisted_sandbox_status(lease.op_kind)?.as_str()
        {
            return Err(invalid());
        }
        let owner_epoch = match lease.op_kind {
            layer2_core::sandbox::lifecycle::MajorOpKind::ReviveSandbox
            | layer2_core::sandbox::lifecycle::MajorOpKind::UpdateSandboxImage => {
                crate::store::receiver_incarnation::read_epoch(&row)?
                    .map_or(0, |epoch| epoch as u64)
            }
            _ => numeric("owner_epoch")?,
        };
        Ok(Some(OperationContext {
            sandbox_id: id.clone(),
            resource: OperationResource::Sandbox,
            lease,
            owner_epoch,
            runtime_generation: numeric("runtime_generation")?,
            attempt,
            quiescence_target: bson::deserialize_from_bson(read_value("op_quiescence_target")?)
                .map_err(|_| invalid())?,
        }))
    }
}
