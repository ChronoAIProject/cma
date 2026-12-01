//! Local retirement companions and readers for historical runtime custody.
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::store::{retirement_debt_is_local, SandboxStoreError, WorkAuthority};
use layer2_core::sandbox::{Agent, AgentCleanupDebt, RuntimeBinding, Sandbox, SandboxHome};
use layer2_core::{AgentId, SandboxId, SubjectId};
use layer3_adapter::receiver_failure::RetirementReceiver;
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession,
};
use serde::{Deserialize, Serialize};

use super::lifecycle_execution::{load_sandbox_agents, LifecycleLoadError};
use super::sandbox_mongo::{
    commit_transaction, is_transient, record_bson, signed, start_transaction, CommitOutcome,
    MongoSandboxStore, DOCUMENT_SCHEMA_VERSION, TRANSACTION_ATTEMPTS,
};
use super::sandboxes::read_sandbox;

pub(super) const FIELD: &str = "native_retirement_action_v1";
pub(crate) mod capture;
mod child_write;
mod parent_write;
pub(super) use parent_write::preserve_custody;
mod reconciliation;
mod transaction;
pub(in crate::store) use capture::{
    debt_writer_error, validate_expected_debts, RetirementInventory,
};
pub(super) use child_write::{adds_obligation, fence_obligation, insert_child};

/// Inventory is captured under the winning parent write and before local
/// references are disabled, so a concurrent publisher cannot escape the seal.
pub(in crate::store) async fn seal_children_and_inventory(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    previous: &Document,
    origin: &crate::store::outbox_debts::Origin,
    at: &str,
    now_ms: i64,
    member: &str,
) -> Result<RetirementInventory, crate::store::sandbox_transactions::ApplyError> {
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

impl MongoSandboxStore {
    pub(crate) async fn retirement_observation(
        &self,
        id: &SandboxId,
    ) -> Result<Option<(RetirementObservation, RetirementFences)>, SandboxStoreError> {
        let row = self
            .sandboxes
            .find_one(doc! {"_id": id.as_str()})
            .projection(doc! {OBSERVATION:1, CHILD_WRITE_FENCE:1, WORKSPACE_ADMISSION_FENCE:1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        let Some(row) = row else { return Ok(None) };
        observation_from(&row)?
            .map(|observation| writer_fences(&row).map(|fences| (observation, fences)))
            .transpose()
    }

    pub(crate) async fn retirement_action(
        &self,
        id: &SandboxId,
    ) -> Result<Option<RetirementAction>, SandboxStoreError> {
        let row = self
            .sandboxes
            .find_one(doc! {"_id": id.as_str()})
            .projection(doc! {FIELD:1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        row.as_ref()
            .map(action_from)
            .transpose()
            .map(Option::flatten)
    }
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

fn observation_from(row: &Document) -> Result<Option<RetirementObservation>, SandboxStoreError> {
    row.get(OBSERVATION)
        .cloned()
        .map(|observation| {
            mongodb::bson::deserialize_from_bson(observation).map_err(|_| {
                SandboxStoreError::Corrupt("native retirement receiver is invalid".into())
            })
        })
        .transpose()
}

fn writer_fences(row: &Document) -> Result<RetirementFences, SandboxStoreError> {
    let mut fences = [None, None];
    for (index, key) in [CHILD_WRITE_FENCE, WORKSPACE_ADMISSION_FENCE]
        .into_iter()
        .enumerate()
    {
        fences[index] = match row.get(key) {
            None => None,
            Some(mongodb::bson::Bson::Int64(value)) if *value >= 0 => Some(*value),
            Some(mongodb::bson::Bson::Int32(value)) if *value >= 0 => Some(i64::from(*value)),
            Some(_) => {
                return Err(SandboxStoreError::Corrupt(
                    "retirement writer fence is invalid".into(),
                ))
            }
        };
    }
    Ok(fences)
}

fn encoded(action: &RetirementAction) -> Result<mongodb::bson::Bson, SandboxStoreError> {
    record_bson(action).map_err(SandboxStoreError::Corrupt)
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

pub(super) fn retryable_body_error(error: &mongodb::error::Error) -> bool {
    !error.contains_label(mongodb::error::UNKNOWN_TRANSACTION_COMMIT_RESULT) && is_transient(error)
}

async fn prepare_terminal_log(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    row: &Document,
    current: &layer2_core::sandbox::Agent,
    next: &layer2_core::sandbox::Agent,
    logs: &[layer2_core::sandbox::AgentLogEntry],
) -> Result<
    crate::store::agent_log_integrity::PreparedAppend,
    crate::store::sandbox_transactions::ApplyError,
> {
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

pub(in crate::store) fn settled_home(
    row: &Document,
    sandbox_id: &SandboxId,
) -> Result<Option<SandboxHome>, crate::store::sandbox_transactions::ApplyError> {
    let lifecycle = row
        .get_document("record")
        .and_then(|record| record.get_document("lifecycle"))
        .map_err(transaction::child_error)?;
    let Some(original) = lifecycle
        .get("home")
        .filter(|home| **home != mongodb::bson::Bson::Null)
    else {
        return Ok(None);
    };
    let mut home: SandboxHome =
        mongodb::bson::deserialize_from_bson(original.clone()).map_err(transaction::child_error)?;
    home.validate(sandbox_id)
        .map_err(transaction::child_error)?;
    let attachment = home.attachment();
    if let Some(native) = home.native_pool.as_mut() {
        if native.cleanup.is_none() {
            let attachment = attachment.as_ref().ok_or_else(|| {
                transaction::child_error("settled native home has no original attachment")
            })?;
            native.cleanup = Some(
                crate::sandbox::home::native_retirement_cleanup(attachment)
                    .map_err(transaction::child_error)?,
            );
        }
        native.cleaned = true;
    }
    home.released = true;
    home.validate(sandbox_id)
        .map_err(transaction::child_error)?;
    Ok(Some(home))
}
