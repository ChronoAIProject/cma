//! Commit explicit scope expansion and its workflow receipt atomically.
use super::*;
use crate::store::sandbox_events::{
    append_and_meter, validate_in_transaction, TransactionEventError,
};
use crate::store::sandbox_mongo::{record_bson, signed, unsigned};
use crate::store::sandboxes::read_sandbox;
use cma_am_mongo_primitives::guarded::{self, GuardedWriteError, TransitionOutcome};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase, SandboxStatus};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxEventKind};
use mongodb::bson::{Bson, Document};

impl MongoSandboxStore {
    pub(crate) async fn grant_access_request_services(
        &self,
        lease: &AgentAccessLease,
    ) -> Result<AgentAccessRecord, AgentAccessError> {
        let at = layer2_core::now_rfc3339();
        transaction!(self, session, { apply_at(self, lease, &at, session).await })
    }
}

#[cfg(test)]
async fn apply(
    store: &MongoSandboxStore,
    lease: &AgentAccessLease,
    session: &mut ClientSession,
) -> TxResult<AgentAccessRecord> {
    apply_at(store, lease, &layer2_core::now_rfc3339(), session).await
}

async fn apply_at(
    store: &MongoSandboxStore,
    lease: &AgentAccessLease,
    at: &str,
    session: &mut ClientSession,
) -> TxResult<AgentAccessRecord> {
    let mut record = super::worker::leased(store, lease, session).await?;
    if !matches!(
        record.phase,
        AgentAccessPhase::Granting | AgentAccessPhase::Reviving
    ) {
        return Err(AgentAccessError::Conflict.into());
    }
    let snapshot = validate_lineage_transaction(store, &record.requester, session, false).await?;
    let value = store
        .sandboxes
        .find_one(doc! {"_id":record.requester.sandbox_id.as_str()})
        .session(&mut *session)
        .await?
        .ok_or(AgentAccessError::NotFound)?;
    let current = read_sandbox(&value).map_err(|_| AgentAccessError::Unavailable)?;
    let pause = retained_lifecycle_lease(&value)?.ok_or(AgentAccessError::Conflict)?;
    if value.get_str("status").ok() != Some(SandboxStatus::Paused.as_str())
        || value.contains_key("channel_reuse_cleanup_execution")
        || current.runtime.is_some()
        || current.credential.pending.is_some()
        || !matches_completed_operation(
            &pause,
            MajorOpKind::PauseSandbox,
            record.progress.pause_operation_id.as_deref(),
        )
        || record.progress.revive_operation_id.is_some()
    {
        return Err(AgentAccessError::Conflict.into());
    }
    let services = record.approved_services()?.to_vec();
    let effective = current.credential.effective_reaches();
    if !effective.iter().all(|service| services.contains(service)) {
        return Err(AgentAccessError::Conflict.into());
    }
    if record.phase == AgentAccessPhase::Reviving {
        if !services.iter().all(|service| effective.contains(service))
            || record.progress.grant_generation_floor
                != Some(current.credential.service_access_generation_floor())
        {
            return Err(AgentAccessError::Conflict.into());
        }
        return Ok(record);
    }
    let last_seq = unsigned(
        value
            .get_i64("last_seq")
            .map_err(|_| AgentAccessError::Unavailable)?,
        "access grant event sequence",
    )
    .map_err(|_| AgentAccessError::Unavailable)?;
    validate_in_transaction(store, &current.id, last_seq, session)
        .await
        .map_err(event_error)?;
    let at = at.to_owned();
    let mut sandbox = current.clone();
    let grant = sandbox
        .grant_service_access(&record.requester.owner, &services, at.clone())
        .map_err(|_| AgentAccessError::Conflict)?;
    fence(store, &snapshot, session).await?;
    if let Some(grant) = grant {
        let event = SandboxEventKind::ServiceAccessGranted { grant };
        current
            .validate_service_access_transaction(&sandbox, &event, &at)
            .map_err(|_| AgentAccessError::Conflict)?;
        let revision = signed(sandbox.revision, "access grant revision")
            .map_err(|_| AgentAccessError::Unavailable)?;
        let credential =
            record_bson(&sandbox.credential).map_err(|_| AgentAccessError::Unavailable)?;
        // Set only fields owned by the grant. The completed pause lease,
        // publication counters and parent runtime evidence remain intact.
        let result = guarded::transition_with_fence(
            &store.sandboxes,
            session,
            current.id.as_str(),
            pause.op_fence,
            SandboxStatus::Paused.as_str(),
            doc! {"$set": {
                "revision": revision,
                "updated_at": &sandbox.updated_at,
                "record.revision": revision,
                "record.updated_at": &sandbox.updated_at,
                "record.credential": credential
            }},
        )
        .await
        .map_err(guard_error)?;
        if result != TransitionOutcome::Applied {
            tracing::debug!(
                sandbox_id = %current.id,
                op_fence = pause.op_fence,
                outcome = ?result,
                "access grant lost its completed pause authority"
            );
            return Err(AgentAccessError::Conflict.into());
        }
        crate::store::sandbox_usage::save::record_saved(store, session, &sandbox, current.revision)
            .await
            .map_err(event_error)?;
        append_and_meter(
            store,
            session,
            &current.id,
            at.clone(),
            event,
            crate::store::sandbox_events::Metering::Unchanged,
        )
        .await
        .map_err(event_error)?;
    }
    let revision = record.revision;
    record.revision += 1;
    record.phase = AgentAccessPhase::Reviving;
    record.progress.grant_generation_floor =
        Some(sandbox.credential.service_access_generation_floor());
    record.updated_at = at;
    replace_leased(store, lease, revision, &record, session).await?;
    Ok(record)
}

pub(super) fn retained_lifecycle_lease(
    row: &Document,
) -> Result<Option<ActiveOpLease>, AgentAccessError> {
    match row.get("op_lease") {
        None | Some(Bson::Null) => Ok(None),
        Some(lease) => mongodb::bson::deserialize_from_bson(lease.clone())
            .map(Some)
            .map_err(|_| AgentAccessError::Unavailable),
    }
}

pub(super) async fn read_sandbox_operation_fence(
    store: &MongoSandboxStore,
    sandbox_id: &layer2_core::SandboxId,
    session: &mut ClientSession,
) -> TxResult<u64> {
    let row = store
        .sandboxes
        .find_one(doc! {"_id": sandbox_id.as_str()})
        .projection(doc! {"op_lease": 1})
        .session(&mut *session)
        .await?
        .ok_or(AgentAccessError::NotFound)?;
    sandbox_operation_fence(&row).map_err(Into::into)
}

pub(super) fn sandbox_operation_fence(row: &Document) -> Result<u64, AgentAccessError> {
    match row.get("op_lease") {
        None | Some(Bson::Null) => Ok(0),
        Some(Bson::Document(lease)) => match lease.get("op_fence") {
            Some(Bson::Int32(fence)) if *fence > 0 => Ok(*fence as u64),
            Some(Bson::Int64(fence)) if *fence > 0 => Ok(*fence as u64),
            _ => Err(AgentAccessError::Unavailable),
        },
        _ => Err(AgentAccessError::Unavailable),
    }
}

pub(in crate::store) fn read_sandbox_for_access_grant(
    row: &Document,
) -> Result<Sandbox, SandboxStoreError> {
    sandbox_operation_fence(row)
        .map_err(|_| SandboxStoreError::Corrupt("invalid access grant Sandbox fence".into()))?;
    if row
        .get_document("op_lease")
        .is_ok_and(|lease| lease.len() == 1)
    {
        // A settled operation may retain only its counter. The caller reads
        // the counter from the original row and has no active operation to hydrate.
        let mut aggregate = row.clone();
        aggregate.remove("op_lease");
        return read_sandbox(&aggregate);
    }
    read_sandbox(row)
}

pub(super) fn matches_completed_operation(
    lease: &ActiveOpLease,
    kind: MajorOpKind,
    operation_id: Option<&str>,
) -> bool {
    lease.op_fence > 0
        && !lease.op_id.is_empty()
        && lease.op_kind == kind
        && lease.phase == OpExecPhase::Executing
        && operation_id == Some(lease.op_id.as_str())
}

fn guard_error(error: GuardedWriteError) -> Error {
    match error {
        GuardedWriteError::Mongo(error) => Error::Driver(error),
        GuardedWriteError::Invalid(_) => AgentAccessError::Unavailable.into(),
    }
}

fn event_error(error: TransactionEventError) -> Error {
    match error {
        TransactionEventError::Driver(error) => Error::Driver(error),
        _ => AgentAccessError::Unavailable.into(),
    }
}

#[cfg(test)]
#[path = "grant_tests.rs"]
pub(in crate::store) mod tests;
