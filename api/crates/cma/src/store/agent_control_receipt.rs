//! Durable identity for one Mongo agent-control invocation.

use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlStoreError, AgentControlTarget, AgentDeleteRequest,
    AgentRuntimeLineage, AgentStopReceipt, AgentStopRequest, SandboxStore, SandboxStoreError,
};
use layer2_core::sandbox::{Agent, AgentStatus, AgentStopReason, SandboxStatus};
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;
use serde::{Deserialize, Serialize};

use super::agent_control_lineage::ControlSnapshot;
use super::agent_control_store::{is_delete_work, is_stop_work, plan_delete, plan_stop};
use super::sandbox_mongo::{record_bson, signed, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION};

pub(super) const STOP_RECEIPT_FIELD: &str = "control_stop_receipt";
pub(super) const DELETE_RECEIPT_FIELD: &str = "control_delete_receipt";
const CONTROL_OPERATION_PREFIX: &str = "ctl_";
const OWNER_STOP_ACKNOWLEDGEMENT: &str = "owner_stop_acknowledgement";

#[path = "agent_restart_control_predecessor.rs"]
mod restart;
pub(super) use restart::{restore_owner_stop, FIELD as RESTART_PREDECESSOR_FIELD};

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    content = "request",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub(super) enum ControlRequest {
    Stop(AgentStopRequest),
    Delete(AgentDeleteRequest),
}

impl ControlRequest {
    pub(super) fn target(&self) -> &AgentControlTarget {
        match self {
            Self::Stop(request) => &request.target,
            Self::Delete(request) => &request.target,
        }
    }

    pub(super) fn plan(
        &self,
        current: Agent,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        match self {
            Self::Stop(request) => plan_stop(current, request),
            Self::Delete(request) => plan_delete(current, request),
        }
    }

    pub(super) fn plan_with_lineage(
        &self,
        snapshot: &ControlSnapshot,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        match self.plan(snapshot.agent.clone()) {
            Err(AgentControlStoreError::StopReasonConflict) => {
                self.replay_retirement_stop(snapshot)
            }
            Ok(AgentControlResult::Scheduled(mut next)) => {
                if snapshot.sandbox.status == SandboxStatus::Retiring
                    && self.can_release_unused_worktree_claim(&snapshot.row, &snapshot.agent)
                {
                    next.work.cleanup_not_before = None;
                }
                Ok(AgentControlResult::Scheduled(next))
            }
            plan => plan,
        }
    }

    pub(super) fn can_release_unused_worktree_claim(&self, row: &Document, agent: &Agent) -> bool {
        matches!(self, Self::Stop(request) if request.reason == AgentStopReason::SandboxRetired)
            && super::initial_worktree_claim::proves_unused_claim(row, agent)
    }

    pub(super) fn replay_retirement_stop(
        &self,
        snapshot: &ControlSnapshot,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        match self {
            Self::Stop(request)
                if request.replays_retirement_stop(&snapshot.agent, &snapshot.sandbox) =>
            {
                Ok(AgentControlResult::Existing(snapshot.agent.clone()))
            }
            _ => Err(AgentControlStoreError::StopReasonConflict),
        }
    }

    pub(super) fn durable_replay(&self, current: &Agent, scheduled: &Agent) -> bool {
        match self {
            Self::Stop(request) => stop_workflow_descendant(current, &request.reason),
            Self::Delete(request) => {
                delete_workflow_descendant(current, request.target.expected_status)
                    && current.stop_reason == scheduled.stop_reason
                    && current.stopped_at == scheduled.stopped_at
                    && current.failure == scheduled.failure
            }
        }
    }

    fn receipt_field(&self) -> &'static str {
        match self {
            Self::Stop(_) => STOP_RECEIPT_FIELD,
            Self::Delete(_) => DELETE_RECEIPT_FIELD,
        }
    }
}

#[derive(Clone)]
pub(super) struct ControlOperation {
    pub(super) request: ControlRequest,
    operation_id: String,
}

impl ControlOperation {
    pub(super) fn restore(
        request: ControlRequest,
        operation_id: String,
    ) -> Result<Self, AgentControlStoreError> {
        if !operation_id_is_valid(&operation_id) {
            return Err(corrupt("stored Agent control operation ID is invalid"));
        }
        Ok(Self {
            request,
            operation_id,
        })
    }

    pub(super) fn new(request: ControlRequest) -> Self {
        Self {
            request,
            operation_id: format!(
                "{CONTROL_OPERATION_PREFIX}{}",
                uuid::Uuid::new_v4().simple()
            ),
        }
    }

    pub(super) fn id(&self) -> &str {
        &self.operation_id
    }

    pub(super) fn receipt_field(&self) -> &'static str {
        self.request.receipt_field()
    }

    pub(super) fn receipt_update(
        &self,
        scheduled: &Agent,
    ) -> Result<Document, AgentControlStoreError> {
        let scheduled_revision =
            i64::try_from(scheduled.revision).map_err(|_| AgentControlStoreError::Conflict)?;
        self.receipt_at(scheduled_revision)
    }

    pub(super) fn receipt_at(
        &self,
        scheduled_revision: i64,
    ) -> Result<Document, AgentControlStoreError> {
        let receipt = ControlReceipt {
            document_schema_version: DOCUMENT_SCHEMA_VERSION,
            operation_id: self.operation_id.clone(),
            scheduled_revision,
            request: self.request.clone(),
        };
        let receipt = record_bson(&receipt)
            .map_err(|detail| AgentControlStoreError::Corrupt(detail.to_string()))?;
        let mut update = Document::new();
        update.insert(self.request.receipt_field(), receipt);
        Ok(update)
    }

    pub(super) fn delete_after_restart_cancellation(&self) -> Self {
        self.delete_after_restart_teardown(self.request.target().expected_revision)
    }

    pub(super) fn delete_after_restart_teardown(&self, revision: u64) -> Self {
        let mut operation = self.clone();
        if let ControlRequest::Delete(request) = &mut operation.request {
            request.target.expected_status = AgentStatus::Stopped;
            request.target.expected_revision = revision;
        }
        operation
    }

    pub(super) fn was_recorded(&self, receipts: &StoredControlReceipts, scheduled: &Agent) -> bool {
        let receipt = match &self.request {
            ControlRequest::Stop(_) => receipts.stop.as_ref(),
            ControlRequest::Delete(_) => receipts.delete.as_ref(),
        };
        receipt.is_some_and(|receipt| {
            receipt.operation_id == self.operation_id
                && receipt.request == self.request
                && u64::try_from(receipt.scheduled_revision).ok() == Some(scheduled.revision)
        })
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlReceipt {
    document_schema_version: i64,
    operation_id: String,
    scheduled_revision: i64,
    request: ControlRequest,
}

pub(super) struct StoredControlReceipts {
    stop: Option<ControlReceipt>,
    delete: Option<ControlReceipt>,
}

pub(super) fn owner_stop_operation(receipts: &StoredControlReceipts) -> Option<&str> {
    let stop = receipts.stop.as_ref()?;
    matches!(&stop.request, ControlRequest::Stop(request)
        if request.reason == layer2_core::sandbox::AgentStopReason::Owner)
    .then_some(stop.operation_id.as_str())
}

pub(super) fn matches_restart_predecessor(
    row: &Document,
    acceptance: &layer2_core::sandbox::store::AgentRestartAcceptance,
) -> bool {
    restart::matches_acceptance(row, acceptance)
}

pub(super) fn consume_restart_predecessor(
    receipts: &StoredControlReceipts,
    stopped_at: &str,
    acceptance: &layer2_core::sandbox::store::AgentRestartAcceptance,
) -> Result<Document, AgentControlStoreError> {
    let stop = receipts
        .stop
        .as_ref()
        .ok_or(AgentControlStoreError::Conflict)?;
    let ControlRequest::Stop(request) = &stop.request else {
        return Err(AgentControlStoreError::Conflict);
    };
    if request.reason != layer2_core::sandbox::AgentStopReason::Owner
        || receipts.delete.is_some()
        || acceptance.source.stop.operation_id != stop.operation_id
        || layer2_core::seconds_from_rfc3339(&request.requested_at).is_none_or(|requested_at| {
            layer2_core::seconds_from_rfc3339(&acceptance.source.stop.completed_at)
                .is_none_or(|closed_at| closed_at < requested_at)
        })
    {
        return Err(AgentControlStoreError::Conflict);
    }
    restart::encode_predecessor(stop, stopped_at, acceptance)
}

pub(super) fn read_control_receipts(
    document: &Document,
    agent: &Agent,
) -> Result<StoredControlReceipts, AgentControlStoreError> {
    let stop = read_receipt(document, STOP_RECEIPT_FIELD, true)?;
    let delete = read_receipt(document, DELETE_RECEIPT_FIELD, false)?;
    restart::validate_predecessor(document, agent, stop.as_ref(), delete.as_ref())?;
    if stop
        .iter()
        .chain(delete.iter())
        .any(|receipt| !receipt_belongs_to_agent(receipt, agent))
    {
        return Err(corrupt(
            "stored agent control receipt does not match its agent",
        ));
    }
    if stop.as_ref().is_some_and(|receipt| {
        let ControlRequest::Stop(request) = &receipt.request else {
            return true;
        };
        !stop_workflow_descendant(agent, &request.reason)
    }) || delete.as_ref().is_some_and(|receipt| {
        let ControlRequest::Delete(request) = &receipt.request else {
            return true;
        };
        !delete_workflow_descendant(agent, request.target.expected_status)
    }) {
        return Err(corrupt(
            "stored agent control receipt disagrees with the current workflow",
        ));
    }
    if matches!((&stop, &delete), (Some(stop), Some(delete)) if
        delete.scheduled_revision <= stop.scheduled_revision
            || delete.operation_id == stop.operation_id)
    {
        return Err(corrupt("stored agent control receipts are out of order"));
    }
    Ok(StoredControlReceipts { stop, delete })
}

pub(super) async fn observe_owner_stop_receipt(
    store: &MongoSandboxStore,
    agent: &Agent,
) -> Result<bool, SandboxStoreError> {
    let Some(acknowledgement) = store.read_owner_stop_acknowledgement(agent).await? else {
        return Ok(false);
    };
    let sandbox = store.get_sandbox(&agent.sandbox_id).await?;
    Ok(sandbox.is_some_and(|sandbox| {
        crate::sandbox::agent_process_proof::stop_matches_runtime(&acknowledgement.stop, &sandbox)
    }))
}

pub(super) fn has_owner_stop_receipt(row: &Document, agent: &Agent) -> bool {
    read_owner_stop_acknowledgement(row, agent).is_ok_and(|receipt| receipt.is_some())
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OwnerStopAcknowledgement {
    pub stop: AgentStopReceipt,
    pub worktree_id: layer2_core::WorktreeId,
    pub conversation_id: String,
    receipt: DurableAgentControlReceipt,
}

impl OwnerStopAcknowledgement {
    pub(crate) fn from_effect(
        agent: &Agent,
        lease: &ActiveOpLease,
        acknowledgement: &DurableAgentControlReceipt,
        completed_at: String,
    ) -> Result<Self, SandboxStoreError> {
        let DurableAgentControlReceipt::Stop {
            provenance,
            response,
        } = acknowledgement
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let runtime = &provenance.runtime;
        let expected_effect = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("stop_agent");
        if lease.op_kind != MajorOpKind::StopAgent
            || lease.originating_fence() == 0
            || lease.originating_fence() > lease.op_fence
            || response.authority_fence != lease.op_fence
            || provenance.originating_fence != lease.originating_fence()
            || response.receipt.rt_op_id != expected_effect.as_str()
            || response.receipt.slot.0 != agent.id.as_str()
            || response.receipt.live_processes != 0
            || provenance.workspace_id.as_deref() != Some(agent.workspace_id.as_str())
            || runtime.sandbox_id != agent.sandbox_id.as_str()
            || runtime.generation == 0
            || runtime.boot_id.is_empty()
            || runtime.home_identity.is_empty()
            || layer2_core::seconds_from_rfc3339(&completed_at).is_none()
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(Self {
            stop: AgentStopReceipt {
                agent_id: agent.id.clone(),
                workspace_id: agent.workspace_id.clone(),
                runtime: AgentRuntimeLineage {
                    sandbox_id: agent.sandbox_id.clone(),
                    generation: runtime.generation,
                    boot_id: runtime.boot_id.clone(),
                    home_identity: runtime.home_identity.clone(),
                },
                operation_id: lease.op_id.clone(),
                originating_fence: lease.originating_fence(),
                completed_at,
            },
            worktree_id: agent.worktree_id.clone(),
            conversation_id: agent
                .conversation
                .conversation_id
                .as_ref()
                .filter(|conversation| !conversation.trim().is_empty())
                .cloned()
                .ok_or(SandboxStoreError::Conflict)?,
            receipt: acknowledgement.clone(),
        })
    }

    /// Add the receipt to the update that settles this operation under its live fence.
    pub(crate) fn settlement_fields(&self) -> Result<Document, SandboxStoreError> {
        let acknowledgement =
            record_bson(self).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok(doc! {(OWNER_STOP_ACKNOWLEDGEMENT): acknowledgement})
    }
}

impl MongoSandboxStore {
    /// Publish a Stop and its receipt in the caller's settlement transaction.
    /// The caller must fence the retained runtime and the owning parent records.
    pub(crate) async fn publish_owner_stop_with_acknowledgement(
        &self,
        session: &mut mongodb::ClientSession,
        agent: &Agent,
        lease: &ActiveOpLease,
        acknowledgement: &DurableAgentControlReceipt,
        completed_at: String,
        mut fields: Document,
    ) -> Result<TransitionOutcome, GuardedWriteError> {
        let id = agent.id.as_str();
        match check_fence(&self.agents, session, id, lease.op_fence).await? {
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
            FenceCheck::Current => {}
        }
        if !matches!(fields.get_str("status"), Ok("stopped")) {
            return Err(GuardedWriteError::Invalid(
                "owner Stop must publish Stopped".into(),
            ));
        }
        if agent.requested_stop_reason != Some(AgentStopReason::Owner) {
            return Ok(TransitionOutcome::Superseded);
        }
        let terminal = fields.get("record").cloned().ok_or_else(|| {
            GuardedWriteError::Invalid("owner Stop Agent record is missing".into())
        })?;
        let stopped: Agent = mongodb::bson::deserialize_from_bson(terminal)
            .map_err(|error| GuardedWriteError::Invalid(error.to_string()))?;
        let stopped_revision = signed(stopped.revision, "stopped Agent revision")
            .map_err(GuardedWriteError::Invalid)?;
        if stopped.id != agent.id
            || stopped.owner != agent.owner
            || stopped.sandbox_id != agent.sandbox_id
            || stopped.workspace_id != agent.workspace_id
            || stopped.worktree_id != agent.worktree_id
            || stopped.conversation.conversation_id != agent.conversation.conversation_id
            || stopped.status != AgentStatus::Stopped
            || stopped.stop_reason != Some(AgentStopReason::Owner)
            || stopped.requested_stop_reason.is_some()
            || stopped.stopped_at.as_deref() != Some(completed_at.as_str())
            || agent.revision.checked_add(1) != Some(stopped.revision)
            || !matches!(fields.get_i64("revision"), Ok(revision) if revision == stopped_revision)
        {
            return Err(GuardedWriteError::Invalid(
                "owner Stop publication disagrees with the admitted Agent".into(),
            ));
        }
        if fields
            .keys()
            .any(|field| field == "op_lease" || field.starts_with("op_lease."))
        {
            return Err(GuardedWriteError::Invalid(
                "owner Stop must retain the admitted lease".into(),
            ));
        }
        let recorded =
            OwnerStopAcknowledgement::from_effect(agent, lease, acknowledgement, completed_at)
                .map_err(|error| GuardedWriteError::Invalid(error.to_string()))?;
        fields.extend(
            recorded
                .settlement_fields()
                .map_err(|error| GuardedWriteError::Invalid(error.to_string()))?,
        );
        let revision =
            signed(agent.revision, "owner Stop revision").map_err(GuardedWriteError::Invalid)?;
        let originating_fence = (lease.originating_fence() != lease.op_fence)
            .then(|| signed(lease.originating_fence(), "originating Stop fence"))
            .transpose()
            .map_err(GuardedWriteError::Invalid)?;
        transition_with_fence_where(
            &self.agents,
            session,
            id,
            lease.op_fence,
            "stopping",
            doc! {
                "owner": agent.owner.as_str(),
                "workspace_id": agent.workspace_id.as_str(),
                "sandbox_id": agent.sandbox_id.as_str(),
                "worktree_id": agent.worktree_id.as_str(),
                "revision": revision,
                "op_lease.op_id": &lease.op_id,
                "op_lease.op_kind": "stop_agent",
                "op_lease.phase": "executing",
                "op_lease.owner_member": &lease.owner_member,
                "op_lease.admitted_fence": originating_fence,
                "$expr": {
                    "$and": [
                        {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                        {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
                    ],
                },
            },
            doc! {"$set": fields},
        )
        .await
    }

    pub(crate) async fn read_owner_stop_acknowledgement(
        &self,
        agent: &Agent,
    ) -> Result<Option<OwnerStopAcknowledgement>, SandboxStoreError> {
        let revision =
            signed(agent.revision, "owner Stop revision").map_err(SandboxStoreError::Corrupt)?;
        let row = self.agents
            .find_one(doc! {"_id": agent.id.as_str(), "owner": agent.owner.as_str(), "revision": revision})
            .projection(doc! {(OWNER_STOP_ACKNOWLEDGEMENT): 1, "op_lease": 1})
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .ok_or(SandboxStoreError::Conflict)?;
        read_owner_stop_acknowledgement(&row, agent)
    }
}

fn read_owner_stop_acknowledgement(
    row: &Document,
    agent: &Agent,
) -> Result<Option<OwnerStopAcknowledgement>, SandboxStoreError> {
    let Some(value) = row.get(OWNER_STOP_ACKNOWLEDGEMENT) else {
        return Ok(None);
    };
    let evidence: OwnerStopAcknowledgement = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let Some(raw_lease) = row.get("op_lease") else {
        return Err(SandboxStoreError::Conflict);
    };
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_bson(raw_lease.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let completed_at = layer2_core::seconds_from_rfc3339(&evidence.stop.completed_at);
    if agent
        .requested_stop_reason
        .as_ref()
        .or(agent.stop_reason.as_ref())
        != Some(&AgentStopReason::Owner)
        || (agent.status == AgentStatus::Stopped
            && completed_at
                .zip(
                    agent
                        .stopped_at
                        .as_deref()
                        .and_then(layer2_core::seconds_from_rfc3339),
                )
                .is_none_or(|(completed, stopped)| completed > stopped))
        || OwnerStopAcknowledgement::from_effect(
            agent,
            &lease,
            &evidence.receipt,
            evidence.stop.completed_at.clone(),
        )? != evidence
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(Some(evidence))
}

fn receipt_belongs_to_agent(receipt: &ControlReceipt, agent: &Agent) -> bool {
    let target = receipt.request.target();
    target.agent_id == agent.id
        && target.worktree_id == agent.worktree_id
        && target.workspace_id == agent.workspace_id
        && target.sandbox_id == agent.sandbox_id
        && target.owner == agent.owner
        && u64::try_from(receipt.scheduled_revision)
            .is_ok_and(|revision| revision <= agent.revision)
}

fn read_receipt(
    document: &Document,
    field: &str,
    stop: bool,
) -> Result<Option<ControlReceipt>, AgentControlStoreError> {
    let Some(value) = document.get(field) else {
        return Ok(None);
    };
    let receipt: ControlReceipt = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| corrupt(&format!("stored {field} is invalid: {error}")))?;
    validate_receipt(&receipt, field, stop)?;
    Ok(Some(receipt))
}

fn validate_receipt(
    receipt: &ControlReceipt,
    field: &str,
    stop: bool,
) -> Result<(), AgentControlStoreError> {
    let expected_revision = receipt
        .request
        .target()
        .expected_revision
        .checked_add(1)
        .and_then(|revision| i64::try_from(revision).ok());
    let request_kind_matches = matches!(receipt.request, ControlRequest::Stop(_)) == stop;
    let request_status_matches = match &receipt.request {
        ControlRequest::Stop(request) => request.target.expected_status.is_live(),
        ControlRequest::Delete(request) => matches!(
            request.target.expected_status,
            AgentStatus::Stopped | AgentStatus::Failed
        ),
    };
    if receipt.document_schema_version != DOCUMENT_SCHEMA_VERSION
        || !operation_id_is_valid(&receipt.operation_id)
        || expected_revision != Some(receipt.scheduled_revision)
        || !request_kind_matches
        || !request_status_matches
    {
        return Err(corrupt(&format!("stored {field} is inconsistent")));
    }
    Ok(())
}

fn operation_id_is_valid(value: &str) -> bool {
    value
        .strip_prefix(CONTROL_OPERATION_PREFIX)
        .is_some_and(|suffix| {
            suffix.len() == 32
                && suffix
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
}

fn stop_workflow_descendant(
    current: &Agent,
    reason: &layer2_core::sandbox::AgentStopReason,
) -> bool {
    if current.status.is_live() {
        return current.requested_stop_reason.as_ref() == Some(reason)
            && current.stop_reason.is_none()
            && current.stopped_at.is_none()
            && current.deleted_at.is_none()
            && is_stop_work(current.work.step);
    }
    if current.status == AgentStatus::Stopped {
        return current.requested_stop_reason.is_none()
            && current.stop_reason.as_ref() == Some(reason)
            && current.stopped_at.is_some()
            && current.deleted_at.is_none()
            && (current.work.step == layer2_core::sandbox::AgentWorkStep::None
                || is_delete_work(current.work.step));
    }
    current.status == AgentStatus::Deleted
        && current.requested_stop_reason.is_none()
        && current.stop_reason.as_ref() == Some(reason)
        && current.stopped_at.is_some()
        && current.deleted_at.is_some()
        && (current.work.step == layer2_core::sandbox::AgentWorkStep::None
            || is_delete_work(current.work.step))
}

fn delete_workflow_descendant(current: &Agent, scheduled_from: AgentStatus) -> bool {
    if current.status == scheduled_from
        && matches!(scheduled_from, AgentStatus::Stopped | AgentStatus::Failed)
    {
        return current.requested_stop_reason.is_none()
            && current.deleted_at.is_none()
            && is_delete_work(current.work.step);
    }
    current.status == AgentStatus::Deleted
        && current.requested_stop_reason.is_none()
        && current.deleted_at.is_some()
        && (current.work.step == layer2_core::sandbox::AgentWorkStep::None
            || is_delete_work(current.work.step))
}

fn corrupt(detail: &str) -> AgentControlStoreError {
    AgentControlStoreError::Corrupt(detail.into())
}
