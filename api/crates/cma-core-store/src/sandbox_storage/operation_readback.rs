use crate::work_schema::numbered_phase::{sandbox_phase_filter, SandboxPhaseContext};
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource};
use futures_util::TryStreamExt;
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase, SandboxStatus as OperationStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;

type PersistedStatus = fn(MajorOpKind) -> Result<OperationStatus, SandboxStoreError>;
type ReadEpoch = fn(&Document) -> Result<Option<i64>, SandboxStoreError>;

impl CoreStore {
    pub async fn read_admitted_sandbox_operation(
        &self,
        id: &SandboxId,
        shard_id: u16,
        read_epoch: ReadEpoch,
        persisted_sandbox_status: PersistedStatus,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        Ok(self
            .admitted_sandbox_operation_with_clock(
                id,
                shard_id,
                read_epoch,
                persisted_sandbox_status,
            )
            .await?
            .map(|(operation, _)| operation))
    }

    // formal: open — Refuse the wrong shard and return the operation and clock sampled from the same row. | admitted_sandbox_operation_with_clock
    pub async fn admitted_sandbox_operation_with_clock(
        &self,
        id: &SandboxId,
        shard_id: u16,
        read_epoch: ReadEpoch,
        persisted_sandbox_status: PersistedStatus,
    ) -> Result<Option<(OperationContext, i64)>, SandboxStoreError> {
        if shard_id != layer2_core::sandbox_shard_id(id.as_str()) {
            return Err(SandboxStoreError::Conflict);
        }
        let Some(row) = self
            .sandboxes()
            .find_one(admitted_filter(id, shard_id))
            .read_concern(ReadConcern::majority())
            .projection(admitted_projection())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        else {
            return Ok(None);
        };
        Ok(Some((
            admitted_operation_from_row(id, &row, read_epoch, persisted_sandbox_status)?,
            server_now(&row)?,
        )))
    }

    /// Read the admitted context and evaluate the exact live phase on that same row.
    /// Create and executing Revive also need this row's dispatch and binding.
    // formal: open — Retain the same context and held operation facets and include binding only for a Create or executing Revive. | receiver_operation_observation
    pub async fn receiver_operation_observation(
        &self,
        expected: &OperationContext,
        read_epoch: ReadEpoch,
        persisted_sandbox_status: PersistedStatus,
    ) -> Result<Option<(OperationContext, i64, Option<Document>)>, SandboxStoreError> {
        let id = &expected.sandbox_id;
        let phase = live_sandbox_phase_filter(
            persisted_sandbox_status(expected.lease.op_kind)?.as_str(),
            expected,
        )?;
        let mut held = vec![doc! {"$match": phase}];
        let needs_binding = match expected.lease.op_kind {
            MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox => true,
            MajorOpKind::ReviveSandbox => expected.lease.phase == OpExecPhase::Executing,
            _ => false,
        };
        if !needs_binding {
            held.push(doc! {"$project": {"_id": 1}});
        }
        let context = admitted_projection();
        // Both branches consume one indexed input document. Emit separate results
        // so the clock and projection never enlarge a maximum-size Sandbox row.
        let pipeline = [
            doc! {"$match": admitted_filter(id, layer2_core::sandbox_shard_id(id.as_str()))},
            doc! {"$facet": {"context": [{"$project": context}], "held": held}},
            doc! {"$project": {"observations": {"$concatArrays": ["$context", "$held"]}}},
            doc! {"$unwind": "$observations"},
            doc! {"$replaceWith": "$observations"},
        ];
        let unavailable =
            |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let mut cursor = self
            .sandboxes()
            .aggregate(pipeline)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        let Some(metadata) = cursor.try_next().await.map_err(unavailable)? else {
            return Ok(None);
        };
        let current =
            admitted_operation_from_row(id, &metadata, read_epoch, persisted_sandbox_status)?;
        Ok(Some((
            current,
            server_now(&metadata)?,
            cursor.try_next().await.map_err(unavailable)?,
        )))
    }
}

// formal: open — Decode the exact admitted status, lease, receiver epoch, generation, attempt and target. | admitted_sandbox_operation_with_clock
fn admitted_operation_from_row(
    id: &SandboxId,
    row: &Document,
    read_epoch: ReadEpoch,
    persisted_sandbox_status: PersistedStatus,
) -> Result<OperationContext, SandboxStoreError> {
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
            read_epoch(row)?.map_or(0, |epoch| epoch as u64)
        }
        _ => numeric("owner_epoch")?,
    };
    Ok(OperationContext {
        sandbox_id: id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch,
        runtime_generation: numeric("runtime_generation")?,
        attempt,
        quiescence_target: bson::deserialize_from_bson(read_value("op_quiescence_target")?)
            .map_err(|_| invalid())?,
    })
}

// formal: open — Bind the live filter to the observed operation's exact Sandbox fields.
pub(super) fn live_sandbox_phase_filter(
    status: &str,
    context: &OperationContext,
) -> Result<Document, SandboxStoreError> {
    sandbox_phase_filter(
        status,
        &SandboxPhaseContext {
            is_sandbox: matches!(&context.resource, OperationResource::Sandbox),
            sandbox_id: &context.sandbox_id,
            lease: &context.lease,
            owner_epoch: context.owner_epoch,
            runtime_generation: context.runtime_generation,
            attempt: context.attempt,
            quiescence_target: &context.quiescence_target,
        },
        context.lease.phase,
        true,
    )
}

fn admitted_filter(id: &SandboxId, shard_id: u16) -> Document {
    doc! {
        "_id": id.as_str(),
        "shard_id": i32::from(shard_id),
        "status": { "$in": ["provisioning", "pausing", "reviving", "rotating"] },
        "op_lease.phase": { "$in": ["executing", "fencing_rollback"] },
        "$or": [
            { "op_retry_at_ms": null },
            { "$expr": { "$lte": ["$op_retry_at_ms", { "$toLong": "$$NOW" }] } },
        ],
    }
}

fn server_now(row: &Document) -> Result<i64, SandboxStoreError> {
    row.get_i64("server_now_ms")
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn admitted_projection() -> Document {
    doc! {
        "server_now_ms": {"$toLong": "$$NOW"},
        "status": 1,
        "op_lease": 1,
        "op_attempt": 1,
        "owner_epoch": 1,
        "runtime_generation": 1,
        "op_quiescence_target": 1,
    }
}
