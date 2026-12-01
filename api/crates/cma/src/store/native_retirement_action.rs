//! Local retirement companions and readers for historical runtime custody.
use crate::sandbox::native_retire::{
    mark_home_released, RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::store::outbox_debts::{Origin, WriterError};
use crate::store::sandbox_transactions::atomic_retire::{
    publish_in_transaction, seal_in_transaction, Seal,
};
use crate::store::sandbox_transactions::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{retirement_debt_is_local, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentCleanupDebt, RuntimeBinding, Sandbox, SandboxHome};
use layer2_core::{AgentId, SandboxId, SubjectId};
use layer3_adapter::receiver_failure::RetirementReceiver;
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession,
};
use serde::{Deserialize, Serialize};

use super::sandbox_mongo::{
    commit_transaction, is_transient, record_bson, signed, start_transaction, CommitOutcome,
    MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};

pub(super) const FIELD: &str = "native_retirement_action_v1";
pub(in crate::store) const REVIEWED_RECEIPT_FIELD: &str = "reviewed_retirement_v1";
pub(crate) mod capture;
mod child_write;
mod parent_write;
pub(super) use parent_write::preserve_custody;
mod reconciliation;
mod transaction;
pub(in crate::store) use capture::{validate_expected_debts, RetirementInventory};
pub(super) use child_write::{adds_obligation, fence_obligation, insert_child};
pub(in crate::store) use transaction::slot_release_origin;
use transaction::unavailable;
/// Reserve past occupied U4 identities and retain each reservation in the seal.
pub(in crate::store) async fn advance_past_migrated_debt(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    request: &RetireRequest<'_>,
    mut lease: ActiveOpLease,
    has_predecessor: bool,
) -> Result<ActiveOpLease, ApplyError> {
    use layer2_core::CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease};
    let database = store.client.database(&store.sandboxes.namespace().db);
    let debts = database.collection::<Document>("outbox_debts");
    loop {
        let keys = layer2_core::DeterministicKeyTree::new(
            request.sandbox_id.as_str(),
            request.op_id,
            lease.op_fence,
        );
        let candidate_keys = [CredentialRevoke, ChannelUnbind, HomeStorageRelease]
            .map(|kind| keys.compensation_debt_key(kind));
        let occupied = debts.find_one(doc! {
            "_id": { "$in": candidate_keys.to_vec() },
            "sandbox_id": request.sandbox_id.as_str(), "owner_id": request.owner.as_str(),
            "op_fence": signed(lease.op_fence, "retirement fence").map_err(transaction::child_error)?,
            "op_id": { "$exists": false },
            "resource_id": { "$exists": false },
            "resource_kind": { "$exists": false },
        }).projection(doc! { "_id": 0, "key": "$_id", "kind": 1, "origin_fence": "$op_fence" })
            .session(&mut *tx).await.map_err(ApplyError::Driver)?;
        let Some(occupied) = occupied else {
            return Ok(lease);
        };
        let proof = has_predecessor
            .then(|| doc! { "$push": { "retirement_preemption.reserved_debts": occupied } })
            .unwrap_or_default();
        let encoded =
            mongodb::bson::serialize_to_document(&lease).map_err(transaction::child_error)?;
        let reserved = transaction::preempt_resource(
            &store.sandboxes,
            tx,
            request.sandbox_id.as_str(),
            &encoded,
            proof,
        )
        .await?;
        if reserved != lease.op_fence {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        lease.op_fence = reserved
            .checked_add(1)
            .ok_or_else(|| transaction::child_error("retirement fence overflow"))?;
    }
}

/// Capture inventory under the winning parent write before disabling local references.
pub(in crate::store) async fn seal_children_and_inventory(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    previous: &Document,
    origin: &Origin,
    at: &str,
    now_ms: i64,
    member: &str,
) -> Result<RetirementInventory, ApplyError> {
    let mut inventory = capture::retirement_inventory(store, tx, previous, origin).await?;
    transaction::close_hierarchy(store, tx, origin, at, now_ms, member).await?;
    inventory.channels = crate::store::trigger_definitions::disable_owned_triggers(
        store,
        tx,
        &origin.sandbox_id,
        &origin.owner_id,
    )
    .await
    .map_err(transaction::child_error)?;
    Ok(inventory)
}

pub(super) const OBSERVATION: &str = "native_retirement_receiver_v1";
const CHILD_WRITE_FENCE: &str = "native_retirement_writer_fence";
const WORKSPACE_ADMISSION_FENCE: &str = "workspace_admission_fence";

pub(crate) type RetirementFences = [Option<i64>; 2];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetirementObservation {
    pub owner: SubjectId,
    pub binding: RuntimeBinding,
    pub receiver: RetirementReceiver,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum RetirementPhase {
    Admitted,
    // Dispatch is authorized. Its result may still be unknown or not yet sent.
    Dispatching,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RetirementAction {
    pub id: String,
    pub sandbox: SandboxId,
    pub observation: RetirementObservation,
    pub home: Box<SandboxHome>,
    pub phase: RetirementPhase,
    children: Vec<RetirementChild>,
    writer_fences: RetirementFences,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RetirementChild {
    id: AgentId,
    debt: Vec<AgentCleanupDebt>,
}

impl RetirementAction {
    pub(crate) fn matches(&self, parent: &Sandbox) -> bool {
        self.sandbox == parent.id
            && self.observation.matches(parent)
            && parent.lifecycle.home.as_ref() == Some(&self.home)
    }

    pub(crate) fn covers(
        &self,
        parent: &Sandbox,
        agents: &[Agent],
    ) -> Result<bool, SandboxStoreError> {
        let current = participants(parent, agents)?;
        Ok(current.len() == self.children.len()
            && current
                .iter()
                .zip(&self.children)
                .all(|(current, admitted)| {
                    current.id == admitted.id
                        && current.debt.iter().all(|debt| admitted.debt.contains(debt))
                }))
    }
}

impl RetirementObservation {
    pub(crate) fn matches(&self, parent: &Sandbox) -> bool {
        parent.status == layer2_core::sandbox::SandboxStatus::Retiring
            && self.owner == parent.owner
            && Some(&self.binding) == parent.runtime.as_ref()
            && self.receiver.runtime.as_str() == self.binding.runtime_id
            && self.receiver.owner.validate().is_ok()
    }
}

fn participants(
    parent: &Sandbox,
    agents: &[Agent],
) -> Result<Vec<RetirementChild>, SandboxStoreError> {
    if agents.len() > layer2_core::sandbox::store::MAX_SANDBOX_LIFECYCLE_AGENTS
        || agents.iter().any(|agent| {
            agent.sandbox_id != parent.id
                || agent.owner != parent.owner
                || !retirement_debt_is_local(agent)
        })
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut children = agents
        .iter()
        .map(|agent| RetirementChild {
            id: agent.id.clone(),
            debt: agent.work.cleanup_debt.clone(),
        })
        .collect::<Vec<_>>();
    children.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    if children.windows(2).any(|pair| pair[0].id == pair[1].id) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(children)
}

pub(super) fn action_from(row: &Document) -> Result<Option<RetirementAction>, SandboxStoreError> {
    row.get(FIELD)
        .cloned()
        .map(|action| {
            mongodb::bson::deserialize_from_bson(action).map_err(|_| {
                SandboxStoreError::Corrupt("native retirement action is invalid".into())
            })
        })
        .transpose()
}

pub(super) fn retryable_body_error(error: &mongodb::error::Error) -> bool {
    is_transient(error) || error.get_custom::<OutboxIdentityCollision>().is_some()
}

#[derive(Debug)]
struct OutboxIdentityCollision(mongodb::error::Error);

pub(in crate::store) fn debt_writer_error(error: WriterError) -> ApplyError {
    match error {
        WriterError::Mongo(error) if is_outbox_identity_collision(&error) => ApplyError::Driver(
            mongodb::error::Error::custom(OutboxIdentityCollision(error)),
        ),
        WriterError::Mongo(error) => ApplyError::Driver(error),
        WriterError::StaleFence | WriterError::Superseded => {
            ApplyError::Domain(SandboxStoreError::Conflict)
        }
        error => ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())),
    }
}

fn is_outbox_identity_collision(error: &mongodb::error::Error) -> bool {
    use mongodb::error::{ErrorKind, WriteFailure, UNKNOWN_TRANSACTION_COMMIT_RESULT};
    let matches = |code, message: &str| {
        let Some((_, constraint)) = message.split_once(" collection: ") else {
            return false;
        };
        let constraint = constraint.split_once(" dup key:").map(|(index, _)| index);
        code == 11000
            && constraint.is_some_and(|index| {
                index
                    .rsplit_once('.')
                    .is_some_and(|(_, collection_and_index)| {
                        matches!(
                            collection_and_index,
                            "outbox_debts index: _id_" | "outbox_debts index: debt_key_1"
                        )
                    })
            })
    };
    if error.contains_label(UNKNOWN_TRANSACTION_COMMIT_RESULT) {
        return false;
    }
    match error.kind.as_ref() {
        ErrorKind::Write(WriteFailure::WriteError(write)) => matches(write.code, &write.message),
        ErrorKind::Command(command) => matches(command.code, &command.message),
        ErrorKind::InsertMany(batch) if batch.write_concern_error.is_none() => {
            batch.write_errors.as_ref().is_some_and(|writes| {
                !writes.is_empty()
                    && writes
                        .iter()
                        .all(|write| matches(write.code, &write.message))
            })
        }
        ErrorKind::BulkWrite(batch) if batch.write_concern_errors.is_empty() => {
            !batch.write_errors.is_empty()
                && batch
                    .write_errors
                    .values()
                    .all(|write| matches(write.code, &write.message))
        }
        _ => false,
    }
}

async fn prepare_terminal_log(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    row: &Document,
    current: &layer2_core::sandbox::Agent,
    next: &layer2_core::sandbox::Agent,
    logs: &[layer2_core::sandbox::AgentLogEntry],
) -> Result<crate::store::agent_log_integrity::PreparedAppend, ApplyError> {
    use crate::store::agent_log_integrity::{
        audit_checkpoint, prepare_append, scan_complete_log_with_session, trusted_summary,
        AppendCapacity, TransactionLogError,
    };
    use crate::store::agent_log_telemetry::ScanCaller;
    let map = |error| match error {
        TransactionLogError::Driver(error) => {
            crate::store::sandbox_transactions::ApplyError::Driver(error)
        }
        TransactionLogError::Domain(error) => {
            crate::store::sandbox_transactions::ApplyError::Domain(error)
        }
    };
    if crate::store::agent_log_segments::read_format(row)
        .map_err(crate::store::sandbox_transactions::ApplyError::Domain)?
        .is_some()
    {
        // Do not write a legacy log row for a segmented source.
        return Err(transaction::child_error(
            "retirement requires the segmented terminal writer",
        ));
    }
    let (summary, semantic) = match trusted_summary(
        store,
        current,
        row,
        ScanCaller::CommandReconciliation,
        tx,
        false,
    )
    .await
    .map_err(map)?
    {
        Some(summary) => {
            let semantic = summary.semantic().cloned().ok_or_else(|| {
                transaction::child_error("terminal log has no semantic checkpoint")
            })?;
            (summary, semantic)
        }
        None => {
            let mut retained = Vec::new();
            let summary = scan_complete_log_with_session(
                ScanCaller::CommandReconciliation,
                store,
                &current.id,
                current.conversation.last_seq,
                tx,
                |entry| {
                    retained.push(entry);
                    Ok(())
                },
            )
            .await
            .map_err(map)?;
            let semantic = audit_checkpoint(store, current, &retained, tx)
                .await
                .map_err(map)?;
            (summary, semantic)
        }
    };
    let semantic = semantic
        .after_append(logs, next)
        .map_err(crate::store::sandbox_transactions::ApplyError::Domain)?;
    prepare_append(
        current,
        &summary,
        logs,
        next.revision,
        semantic,
        AppendCapacity::Delete,
    )
    .map_err(crate::store::sandbox_transactions::ApplyError::Domain)
}

pub(in crate::store) fn retirement_origin_fence(
    row: &Document,
    lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
) -> Result<u64, crate::store::sandbox_transactions::ApplyError> {
    match row
        .get_document("op_lease")
        .map_err(transaction::child_error)?
        .get("admitted_fence")
    {
        None => Ok(lease.op_fence),
        Some(mongodb::bson::Bson::Int64(fence)) => {
            u64::try_from(*fence).map_err(transaction::child_error)
        }
        Some(mongodb::bson::Bson::Int32(fence)) => {
            u64::try_from(*fence).map_err(transaction::child_error)
        }
        Some(_) => Err(transaction::child_error(
            "retirement admission fence is invalid",
        )),
    }
}

pub(in crate::store) fn settled_home_fields(
    row: &Document,
    sandbox_id: &SandboxId,
) -> Result<Document, crate::store::sandbox_transactions::ApplyError> {
    use layer2_core::sandbox::SandboxSupersededHome;
    use mongodb::bson::{self, Bson};
    let lifecycle = row
        .get_document("record")
        .and_then(|record| record.get_document("lifecycle"))
        .map_err(transaction::child_error)?;
    let mut fields = Document::new();
    if let Some(original) = lifecycle.get("home").filter(|home| **home != Bson::Null) {
        let mut home: SandboxHome =
            bson::deserialize_from_bson(original.clone()).map_err(transaction::child_error)?;
        mark_home_released(&mut home, sandbox_id).map_err(transaction::child_error)?;
        fields.insert(
            "record.lifecycle.home",
            record_bson(&home).map_err(transaction::child_error)?,
        );
    }
    if let Some(original) = lifecycle.get("superseded_homes") {
        let mut homes: Vec<SandboxSupersededHome> =
            bson::deserialize_from_bson(original.clone()).map_err(transaction::child_error)?;
        for entry in &mut homes {
            mark_home_released(&mut entry.home, sandbox_id).map_err(transaction::child_error)?;
        }
        fields.insert(
            "record.lifecycle.superseded_homes",
            record_bson(&homes).map_err(transaction::child_error)?,
        );
    }
    Ok(fields)
}

impl MongoSandboxStore {
    #[cfg(test)]
    pub(crate) async fn seal_retirement(
        &self,
        request: &RetireRequest<'_>,
    ) -> Result<RetirementOutcome, SandboxStoreError> {
        self.seal_retirement_with_wake(request, |_, _| {}).await
    }

    pub(crate) async fn seal_retirement_with_wake(
        &self,
        request: &RetireRequest<'_>,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<RetirementOutcome, SandboxStoreError> {
        let outcome = self
            .retirement_transaction(
                async |tx| seal_in_transaction(self, tx, request).await,
                async |result| self.confirm_retirement_seal(result, None).await,
            )
            .await?;
        if matches!(
            outcome,
            RetirementOutcome::Sealed(_) | RetirementOutcome::Replayed(_)
        ) {
            wake(request.sandbox_id, &outcome);
        }
        Ok(outcome)
    }

    pub(crate) async fn publish_retirement(
        &self,
        target: &RetireTarget<'_>,
        now_ms: i64,
        retention: std::time::Duration,
    ) -> Result<RetirementPublication, SandboxStoreError> {
        self.retirement_transaction(
            async |tx| publish_in_transaction(self, tx, target, now_ms, retention).await,
            async |result| {
                let RetirementPublication::Retired { purge_after } = &result else {
                    return Ok(None);
                };
                let row = self.sandboxes.find_one(doc! {
                    "_id": target.sandbox_id.as_str(),
                    "owner": target.owner.as_str(),
                    "status": "retired",
                    "op_lease.op_id": target.op_id,
                    "op_lease.op_fence": signed(target.write_fence, "retirement publication fence")
                        .map_err(SandboxStoreError::Corrupt)?,
                    "purge_after": purge_after,
                })
                .read_concern(ReadConcern::majority())
                .await
                .map_err(unavailable)?;
                let Some(row) = row else { return Ok(None) };
                let (sandbox, lease, _) = Seal::read_snapshot(&row)?;
                if sandbox.id != *target.sandbox_id
                    || sandbox.owner != *target.owner
                    || sandbox.status != layer2_core::sandbox::SandboxStatus::Retired
                    || sandbox.purge_after.as_deref() != Some(purge_after)
                    || lease.op_id != target.op_id
                    || lease.op_fence != target.write_fence
                {
                    return Err(SandboxStoreError::Corrupt(
                        "retirement publication disagrees with the committed parent".into(),
                    ));
                }
                Ok(Some(result))
            },
        )
        .await
    }
}
