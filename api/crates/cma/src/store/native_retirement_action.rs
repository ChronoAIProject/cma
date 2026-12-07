//! Local retirement companions and readers for historical runtime custody.
use crate::sandbox::native_retire::{mark_home_released, RetireRequest, RetirementOutcome};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::outbox_debts::{Origin, WriterError};
use crate::store::sandbox_transactions::atomic_retire::retire_prefetch::{
    matches_migrated_debt, RetirePrefetch,
};
pub(in crate::store) use crate::store::sandbox_transactions::atomic_retire::retirement_origin_fence;
#[cfg(test)]
use crate::store::sandbox_transactions::atomic_retire::seal_in_transaction;
use crate::store::sandbox_transactions::atomic_retire::seal_in_transaction_with_sandbox;
use crate::store::sandbox_transactions::ApplyError;
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{retirement_debt_is_local, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentCleanupDebt, RuntimeBinding, Sandbox, SandboxHome};
use layer2_core::{AgentId, SandboxId, SubjectId};
use layer3_adapter::receiver_failure::RetirementReceiver;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use serde::{Deserialize, Serialize};

use super::sandbox_mongo::{
    commit_transaction, is_transient, record_bson, signed, start_transaction, CommitOutcome,
    MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};

pub(super) const FIELD: &str = "native_retirement_action_v1";
pub(in crate::store) const REVIEWED_RECEIPT_FIELD: &str = "reviewed_retirement_v1";
pub(in crate::store) mod batch_close;
pub(crate) mod capture;
mod child_write;
mod parent_write;
pub(super) use parent_write::preserve_custody;
mod terminal_log;
mod transaction;
pub(in crate::store) use capture::{validate_expected_debts, RetirementInventory};
pub(in crate::store) use child_write::settle_retired_agent as record_agent_retirement_settlement;
pub(super) use child_write::{adds_obligation, fence_obligation, insert_child};
pub(in crate::store) use terminal_log::publish_legacy_agent_retirement;
use transaction::unavailable;
pub(in crate::store) use transaction::{close_workspaces_and_worktrees, slot_release_origin};
use transaction::{RetirementAttemptError, RetirementTransactionStart};
/// Reserve past occupied U4 identities and retain each reservation in the seal.
pub(in crate::store) async fn advance_past_migrated_debt(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    request: &RetireRequest<'_>,
    mut lease: ActiveOpLease,
    has_predecessor: bool,
    prefetched_debts: Option<&[Document]>,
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
        let fence = signed(lease.op_fence, "retirement fence").map_err(transaction::child_error)?;
        if prefetched_debts.is_some_and(|rows| {
            !rows
                .iter()
                .any(|row| matches_migrated_debt(row, &candidate_keys, fence))
        }) {
            return Ok(lease);
        }
        let occupied = debts
            .find_one(doc! {
                "_id": { "$in": candidate_keys.to_vec() },
                "sandbox_id": request.sandbox_id.as_str(), "owner_id": request.owner.as_str(),
                "op_fence": fence,
                "op_id": { "$exists": false },
                "resource_id": { "$exists": false },
                "resource_kind": { "$exists": false },
            })
            .projection(doc! { "_id": 0, "key": "$_id", "kind": 1, "origin_fence": "$op_fence" })
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?;
        let Some(occupied) = occupied else {
            return Ok(lease);
        };
        let proof = if has_predecessor {
            doc! { "$push": { "retirement_preemption.reserved_debts": occupied } }
        } else {
            Document::default()
        };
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
#[allow(clippy::too_many_arguments)]
pub(in crate::store) async fn seal_children_and_inventory(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    previous: &Document,
    origin: &Origin,
    at: &str,
    now_ms: i64,
    member: &str,
    prefetch: &mut RetirePrefetch,
) -> Result<RetirementInventory, ApplyError> {
    let mut inventory = scope
        .capture_retirement_inventory(store, previous, origin, Some(prefetch))
        .await?;
    let (deferred_legacy_agents, removed_workspace_ids) =
        transaction::close_hierarchy(store, scope, origin, at, now_ms, member, Some(prefetch))
            .await?;
    inventory.deferred_legacy_agents = deferred_legacy_agents;
    inventory.removed_workspace_ids = removed_workspace_ids;
    inventory.channels = scope
        .disable_retirement_triggers(store, origin, Some(std::mem::take(&mut prefetch.bindings)))
        .await?;
    Ok(inventory)
}

pub(super) const OBSERVATION: &str = "native_retirement_receiver_v1";
const CHILD_WRITE_FENCE: &str = "native_retirement_writer_fence";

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

#[cfg(test)]
fn seal_in_transaction_boxed<'a, 'session>(
    store: &'a MongoSandboxStore,
    scope: &'a mut TransactionScope<'session>,
    request: &'a RetireRequest<'a>,
) -> futures_util::future::BoxFuture<
    'a,
    Result<RetirementOutcome, crate::store::sandbox_transactions::ApplyError>,
> {
    Box::pin(seal_in_transaction(store, scope, request))
}

fn seal_in_transaction_with_sandbox_boxed<'a, 'session>(
    store: &'a MongoSandboxStore,
    scope: &'a mut TransactionScope<'session>,
    request: &'a RetireRequest<'a>,
    reject_retained_transition: bool,
) -> futures_util::future::BoxFuture<
    'a,
    Result<(RetirementOutcome, Sandbox), crate::store::sandbox_transactions::ApplyError>,
> {
    Box::pin(seal_in_transaction_with_sandbox(
        store,
        scope,
        request,
        reject_retained_transition,
    ))
}

impl MongoSandboxStore {
    #[cfg(test)]
    pub(crate) async fn seal_retirement_with_wake(
        &self,
        request: &RetireRequest<'_>,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<RetirementOutcome, SandboxStoreError> {
        let write_store = self.clone();
        let verify_store = self.clone();
        let sandbox_id = request.sandbox_id.clone();
        let owner = request.owner.clone();
        let op_id = request.op_id.to_owned();
        let member = request.member.to_owned();
        let now_ms = request.now_ms;
        let outcome = self
            .retirement_transaction_attempts(
                RetirementTransactionStart::CallerScope,
                async move |tx| {
                    let request = RetireRequest {
                        sandbox_id: &sandbox_id,
                        owner: &owner,
                        op_id: &op_id,
                        member: &member,
                        now_ms,
                    };
                    let mut scope = TransactionScope::start(tx)
                        .await
                        .map_err(RetirementAttemptError::Start)?;
                    seal_in_transaction_boxed(&write_store, &mut scope, &request)
                        .await
                        .map_err(RetirementAttemptError::Body)
                },
                async move |result| verify_store.confirm_retirement_seal(result, None).await,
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

    pub(crate) async fn retire_owner_sandbox(
        &self,
        sandbox: &Sandbox,
        requested_at: &str,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<Sandbox, SandboxStoreError> {
        self.retire_owner_sandbox_by_id(&sandbox.owner, &sandbox.id, requested_at, false, wake)
            .await
    }

    pub(crate) async fn retire_owner_sandbox_by_id(
        &self,
        owner: &SubjectId,
        sandbox_id: &SandboxId,
        requested_at: &str,
        reject_retained_transition: bool,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<Sandbox, SandboxStoreError> {
        let now_ms = mongodb::bson::DateTime::parse_rfc3339_str(requested_at)
            .map_err(|_| SandboxStoreError::InvalidTransaction("invalid retirement timestamp"))?
            .timestamp_millis();
        let member = self
            .agent_manager_instance()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "owner retirement has no manager identity",
            ))?;
        let op_id = layer2_core::DeterministicKeyTree::ingress_scope_key(
            owner.as_str(),
            "retire_sandbox",
            sandbox_id.as_str(),
        );
        let write_store = self.clone();
        let verify_store = self.clone();
        let tx_sandbox_id = sandbox_id.clone();
        let tx_owner = owner.clone();
        let tx_op_id = op_id;
        let tx_member = member.to_owned();
        let (outcome, sandbox) = self
            .retirement_transaction_attempts(
                RetirementTransactionStart::CallerScope,
                async move |tx| {
                    let request = RetireRequest {
                        sandbox_id: &tx_sandbox_id,
                        owner: &tx_owner,
                        op_id: &tx_op_id,
                        member: &tx_member,
                        now_ms,
                    };
                    let mut scope = TransactionScope::start(tx)
                        .await
                        .map_err(RetirementAttemptError::Start)?;
                    seal_in_transaction_with_sandbox_boxed(
                        &write_store,
                        &mut scope,
                        &request,
                        reject_retained_transition,
                    )
                    .await
                    .map_err(RetirementAttemptError::Body)
                },
                async move |(outcome, _)| {
                    verify_store
                        .confirm_retirement_seal_with_sandbox(outcome)
                        .await
                },
            )
            .await?;
        if matches!(
            outcome,
            RetirementOutcome::Sealed(_) | RetirementOutcome::Replayed(_)
        ) {
            wake(sandbox_id, &outcome);
        }
        Ok(sandbox)
    }
}
