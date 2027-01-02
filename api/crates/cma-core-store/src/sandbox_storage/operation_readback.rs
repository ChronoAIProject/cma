use crate::agent_stop_evidence::rules::required_value;
use crate::work_schema::numbered_phase::{sandbox_phase_filter, SandboxPhaseContext};
use crate::CoreStore;
use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource};
use futures_util::{future::BoxFuture, TryStreamExt};
use layer2_core::ids::SandboxId;
use layer2_core::sandbox::lifecycle::{MajorOpKind, SandboxStatus as OperationStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::{ClientSession, Collection};
use std::future::Future;

pub mod rules;
#[cfg(test)]
mod tests;
use rules::{
    admitted_numeric_value, admitted_owner_epoch, admitted_query, admitted_shard_matches,
    held_observation_includes_binding, read_admitted_status, read_admitted_with_clock,
    AdmittedNumber, AdmittedNumericField,
};

const INVALID_OPERATION: &str = "invalid admitted Sandbox operation";

pub(crate) type PersistedStatus = fn(MajorOpKind) -> Result<OperationStatus, SandboxStoreError>;
type ReadEpoch = fn(&Document) -> Result<Option<i64>, SandboxStoreError>;

/// Bounds the wait for the readback of one unknown commit.
pub trait OperationCommitReadback: Sync {
    /// Return the row that proves the commit, or the original commit error.
    fn read_operation_commit<'a>(
        &'a self,
        session: &'a ClientSession,
        predicate: Document,
        error: mongodb::error::Error,
    ) -> BoxFuture<'a, Result<Document, SandboxStoreError>>;
}

impl CoreStore {
    /// A commit can take effect before it becomes majority-visible. Read at or
    /// after the operation time of the uncertain response.
    // formal: no decision — Read the Sandbox row that this commit would have written.
    pub fn operation_commit_reader(
        &self,
        session: &ClientSession,
        predicate: Document,
        error: &mongodb::error::Error,
    ) -> Result<
        impl Future<Output = mongodb::error::Result<Option<Document>>> + Send + 'static,
        SandboxStoreError,
    > {
        self.commit_reader(self.sandboxes(), session, predicate, error)
    }

    // formal: core — Read this collection at the time of the operation. Without one, the original error is returned. | MongoDB driver | The session reports its time, the server reads at it. | agent_stop_evidence::rules::required_value
    pub(crate) fn commit_reader(
        &self,
        collection: Collection<Document>,
        session: &ClientSession,
        predicate: Document,
        error: &mongodb::error::Error,
    ) -> Result<
        impl Future<Output = mongodb::error::Result<Option<Document>>> + Send + 'static,
        SandboxStoreError,
    > {
        let at = required_value(
            session.operation_time(),
            SandboxStoreError::Unavailable(error.to_string()),
        )?;
        let client = self.database().client().clone();
        Ok(async move {
            let mut readback = client.start_session().await?;
            readback.advance_operation_time(at);
            collection
                .find_one(predicate)
                .read_concern(ReadConcern::majority())
                .session(&mut readback)
                .await
        })
    }

    // formal: blocked — Forward the original read result and discard its sampled clock. | MongoDB driver | No choice here. Decided by sandbox_storage::operation_readback::rules::admitted_shard_matches and sandbox_storage::operation_readback::rules::read_admitted_with_clock. | operation_readback::another_shard_is_refused_before_the_read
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

    // formal: core — Refuse the wrong shard before reading and decode the operation and clock from one row. | MongoDB find_one, BSON | read_admitted_with_clock preserves the first row decoder error of the majority read. | sandbox_storage::operation_readback::rules::admitted_shard_matches
    pub async fn admitted_sandbox_operation_with_clock(
        &self,
        id: &SandboxId,
        shard_id: u16,
        read_epoch: ReadEpoch,
        persisted_sandbox_status: PersistedStatus,
    ) -> Result<Option<(OperationContext, i64)>, SandboxStoreError> {
        if !admitted_shard_matches(shard_id, layer2_core::sandbox_shard_id(id.as_str())) {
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
        admitted_operation_and_clock(id, &row, read_epoch, persisted_sandbox_status).map(Some)
    }

    /// Read the admitted context and evaluate the exact live phase on that same row.
    /// Create and executing Revive also need this row's dispatch and binding.
    // formal: core — Keep the original indexed row and include its held binding only for Create or executing Revive. | MongoDB aggregate and cursor | The phase plan selects the row and read_admitted_with_clock keeps the metadata, clock and held-row order. | sandbox_storage::operation_readback::rules::held_observation_includes_binding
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
        let needs_binding =
            held_observation_includes_binding(expected.lease.op_kind, expected.lease.phase);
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
        let (current, clock) =
            admitted_operation_and_clock(id, &metadata, read_epoch, persisted_sandbox_status)?;
        Ok(Some((
            current,
            clock,
            cursor.try_next().await.map_err(unavailable)?,
        )))
    }
}

// formal: core — Decode the exact admitted operation in the original read order. | BSON and retained epoch decoder | admitted_number reads the numbers and admitted_status_matches compares the status. Only the operation kind selects the epoch decoder. | sandbox_storage::operation_readback::rules::admitted_owner_epoch
fn admitted_operation_from_row(
    id: &SandboxId,
    row: &Document,
    read_epoch: ReadEpoch,
    persisted_sandbox_status: PersistedStatus,
) -> Result<OperationContext, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt(INVALID_OPERATION.into());
    let read_value = |field| row.get(field).cloned().ok_or_else(invalid);
    let attempt = u32::try_from(admitted_number(row, "op_attempt", AdmittedNumber::Attempt)?)
        .map_err(|_| invalid())?;
    let lease = bson::deserialize_from_bson::<layer2_core::sandbox::lifecycle::ActiveOpLease>(
        read_value("op_lease")?,
    )
    .map_err(|_| invalid())?;
    if !admitted_status_matches(row, lease.op_kind, persisted_sandbox_status)? {
        return Err(invalid());
    }
    let owner_epoch = admitted_owner_epoch(
        lease.op_kind,
        || read_epoch(row),
        || admitted_number(row, "owner_epoch", AdmittedNumber::Required),
    )?;
    Ok(OperationContext {
        sandbox_id: id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch,
        runtime_generation: admitted_number(row, "runtime_generation", AdmittedNumber::Required)?,
        attempt,
        quiescence_target: bson::deserialize_from_bson(read_value("op_quiescence_target")?)
            .map_err(|_| invalid())?,
    })
}

// formal: core — Read one unsigned number. Only a missing attempt counts as zero. | BSON Document | Both stored integer widths are widened unchanged. | sandbox_storage::operation_readback::rules::admitted_numeric_value
fn admitted_number(
    row: &Document,
    name: &str,
    kind: AdmittedNumber,
) -> Result<u64, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt(INVALID_OPERATION.into());
    let field = match row.get(name) {
        None => AdmittedNumericField::Missing,
        Some(Bson::Int32(value)) => AdmittedNumericField::Integer(i64::from(*value)),
        Some(Bson::Int64(value)) => AdmittedNumericField::Integer(*value),
        Some(_) => AdmittedNumericField::Other,
    };
    admitted_numeric_value(field, kind).ok_or_else(invalid)
}

// formal: core — Read the stored status before asking for the expected one and keep the first error. | BSON Document | The caller supplies the persisted name of the kind. | sandbox_storage::operation_readback::rules::read_admitted_status
fn admitted_status_matches(
    row: &Document,
    kind: MajorOpKind,
    persisted_sandbox_status: PersistedStatus,
) -> Result<bool, SandboxStoreError> {
    let invalid = || SandboxStoreError::Corrupt(INVALID_OPERATION.into());
    read_admitted_status(row.get_str("status").map_err(|_| invalid()), || {
        persisted_sandbox_status(kind).map(|status| status.as_str())
    })
}

// formal: core — Forward the live filter's actual Sandbox context, target and attempt. | BSON Document | Serialize the held phase with the live lease plan. | work_schema::numbered_phase::rules::plan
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

// formal: core — Render the verified exact Sandbox, phase, status and inclusive retry predicate. | BSON Document | Encode the matching fields and the two retry alternatives. | sandbox_storage::operation_readback::rules::admitted_query
fn admitted_filter(id: &SandboxId, shard_id: u16) -> Document {
    let query = admitted_query(id.as_str(), shard_id);
    doc! {
        (query.id.0): query.id.1,
        (query.shard.0): query.shard.1,
        (query.status.0): { "$in": query.status.1.to_vec() },
        (query.phase.0): { "$in": query.phase.1.to_vec() },
        "$or": [
            { (query.retry.0): null },
            { "$expr": { (query.retry.2): [query.retry.1, { "$toLong": "$$NOW" }] } },
        ],
    }
}

// formal: core — Decode the operation and its sampled clock from the same stored row. | BSON Document | Pass the observed row to each decoder and preserve the first error. | sandbox_storage::operation_readback::rules::read_admitted_with_clock
fn admitted_operation_and_clock(
    id: &SandboxId,
    row: &Document,
    read_epoch: ReadEpoch,
    persisted_sandbox_status: PersistedStatus,
) -> Result<(OperationContext, i64), SandboxStoreError> {
    read_admitted_with_clock(
        admitted_operation_from_row(id, row, read_epoch, persisted_sandbox_status),
        || {
            row.get_i64("server_now_ms")
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        },
    )
}

// formal: blocked — Encode the fixed admitted context and server clock projection. | BSON Document | No choice here. Every name and expression is a constant. | operation_readback::the_admitted_projection_reads_only_the_context_and_the_clock
pub fn admitted_projection() -> Document {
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
