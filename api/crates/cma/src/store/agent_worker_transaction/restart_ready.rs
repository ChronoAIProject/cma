use super::*;
use crate::store::{
    agent_control_lineage::{
        fence_restart_lineage, load_control_snapshot, matches_retained_runtime, LineageError,
    },
    agent_control_transaction::{
        restart::{
            plan::{
                PinnedRestartDispatch, ACTIVE_RESTART_RELAY_PREDECESSOR, ACTIVE_RESTART_STREAM,
                PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
            },
            ACTIVE_RESTART_FIELD,
        },
        restart_dispatch::{read_work, DISPATCH_FIELD},
        restart_live_lease_expression,
    },
};
use layer2_core::sandbox::{
    store::{AgentControlTarget, AgentWorkPublicationLineage},
    SandboxStatus, WorkspaceStatus, WorktreeStatus,
};

pub(in crate::store) const CONNECTION_FIELD: &str = "control_restart_connection_v1";

pub(super) fn fence_live_lease(filter: &mut Document, current: &Agent) {
    if current.status == AgentStatus::Restarting {
        filter.insert("$expr", restart_live_lease_expression());
    }
}

pub(super) async fn finish(
    store: &MongoSandboxStore,
    (row, current, next): (&Document, &Agent, &Agent),
    parents: Option<&AgentWorkPublicationParents>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    if current.status != AgentStatus::Restarting || next.status != AgentStatus::Ready {
        return Ok(());
    }

    let parents = parents.ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let restart = read_work(row, current).map_err(ApplyError::Domain)?;
    let source = restart
        .acceptance
        .source
        .as_ref()
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let open = restart
        .dispatched_open
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    // The ordinary writer has already staged the Agent CAS in this transaction.
    let snapshot = load_control_snapshot(store, &AgentControlTarget::from(next), session, false)
        .await
        .map_err(lineage_error)?;
    if snapshot.agent != *next
        || parents.lineage != AgentWorkPublicationLineage::Authorized
        || snapshot.sandbox.revision != parents.sandbox_revision
        || snapshot.workspace.revision != parents.workspace_revision
        || snapshot.worktree.revision != parents.worktree_revision
        || snapshot.worktree.revision != source.worktree_revision
        || snapshot.sandbox.status != SandboxStatus::Active
        || snapshot.sandbox.operation_lease().is_some()
        || snapshot.sandbox.lifecycle.checkpoint_capture.is_some()
        || !snapshot.sandbox.credential.delivered
        || !matches_retained_runtime(&snapshot.sandbox, &source.stop.runtime)
        || snapshot.workspace.status != WorkspaceStatus::Ready
        || snapshot.worktree.status != WorktreeStatus::Ready
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    fence_restart_lineage(
        store,
        &snapshot,
        &format!("{}:ready", restart.acceptance.operation_id),
        session,
    )
    .await
    .map_err(lineage_error)?;
    let settled = store
        .agents
        .update_one(
            doc! {
                "_id": next.id.as_str(),
                "revision": signed(next.revision, "restart publication revision")
                    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                "control_restart_active_v1.operation_id": &restart.acceptance.operation_id,
                "control_restart_dispatch_v1.operation_id": &open.operation_id,
                "control_restart_dispatch_v1.request_sha256": &open.request_sha256,
            },
            doc! {
                "$set": {(CONNECTION_FIELD): record_bson(&open)
                    .map_err(SandboxStoreError::Corrupt).map_err(ApplyError::Domain)?},
                "$unset": {(ACTIVE_RESTART_FIELD): "", (DISPATCH_FIELD): ""},
            },
        )
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if settled.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    Ok(())
}

fn lineage_error(error: LineageError) -> ApplyError {
    match error {
        LineageError::Driver(error) => ApplyError::Driver(error),
        LineageError::ReceiptCorrupt(detail) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(detail))
        }
        LineageError::Domain(_) => ApplyError::Domain(SandboxStoreError::Conflict),
    }
}

impl MongoSandboxStore {
    pub(crate) async fn publish_scoped_restart_ready(
        &self,
        agent: &Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        dispatch: &PinnedRestartDispatch,
        acknowledgement: &crate::sandbox::agent_process_proof::DurableAgentControlReceipt,
        at: &str,
    ) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, SandboxStoreError> {
        use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
        use crate::store::sandbox_events::{append_in_transaction, TransactionEventError};
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use crate::store::transaction_terminal::GuardedTerminal as _;
        use cma_am_mongo_primitives::guarded::{
            check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
        };
        use layer2_core::sandbox::{
            lifecycle::{MajorOpKind, OpExecPhase},
            store::AgentRestartAcceptance,
            SandboxEventKind,
        };

        let DurableAgentControlReceipt::Restart {
            provenance,
            response,
        } = acknowledgement
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let attachment = &dispatch.attachment;
        let fail = |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let stored_error = |error: LineageError| match error {
            LineageError::Driver(error) => fail(error),
            LineageError::Domain(_) => SandboxStoreError::Conflict,
            LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail),
        };
        let guard_error = |error: cma_am_mongo_primitives::guarded::GuardedWriteError| match error {
            cma_am_mongo_primitives::guarded::GuardedWriteError::Mongo(error) => fail(error),
            cma_am_mongo_primitives::guarded::GuardedWriteError::Invalid(detail) => {
                SandboxStoreError::Corrupt(detail)
            }
        };
        if lease.op_kind != MajorOpKind::RestartAgent
            || lease.phase != OpExecPhase::Executing
            || lease.op_fence == 0
            || response.authority_fence != lease.op_fence
            || response.receipt.reopened.agent_id.as_str() != agent.id.as_str()
            || response.receipt.rt_op_id
                != lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("restart_agent")
                    .as_str()
            || provenance.originating_fence != lease.originating_fence()
            || provenance.workspace_id.as_deref() != Some(agent.workspace_id.as_str())
            || dispatch.operation_id != lease.op_id
            || dispatch.write_fence != lease.op_fence
            || dispatch.provenance != *provenance
            || dispatch.payload.rt_op_id != response.receipt.rt_op_id
            || attachment.operation_id != response.receipt.rt_op_id
            || !attachment.has_valid_sha256()
        {
            return Err(SandboxStoreError::Conflict);
        }

        let mut tx = self.client.start_session().await.map_err(fail)?;
        start_transaction(&mut tx).await.map_err(fail)?;
        match check_fence(&self.agents, &mut tx, agent.id.as_str(), lease.op_fence)
            .await
            .map_err(guard_error)?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
        }
        self.fence_agent_effect_transaction(&agent.id, &mut tx)
            .await
            .map_err(crate::store::agent_ownership::FenceError::into_store)?;
        let snapshot =
            load_control_snapshot(self, &AgentControlTarget::from(agent), &mut tx, false)
                .await
                .map_err(stored_error)?;
        let raw = snapshot
            .row
            .get(ACTIVE_RESTART_FIELD)
            .ok_or(SandboxStoreError::Conflict)?
            .clone();
        let pinned = record_bson(dispatch).map_err(SandboxStoreError::Corrupt)?;
        let accepted: AgentRestartAcceptance = mongodb::bson::deserialize_from_bson(raw.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let source = accepted
            .source
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let reopened_conversation: &str = response.receipt.reopened.conversation_id.0.as_ref();
        if snapshot.agent != *agent
            || snapshot.agent.status != AgentStatus::Restarting
            || snapshot.agent.requested_stop_reason.is_some()
            || snapshot.agent.conversation.active_turn.is_some()
            || accepted.operation_id != lease.op_id
            || snapshot.worktree.revision != source.worktree_revision
            || snapshot.sandbox.status != SandboxStatus::Active
            || !matches_retained_runtime(&snapshot.sandbox, &source.stop.runtime)
            || snapshot.workspace.status != WorkspaceStatus::Ready
            || snapshot.worktree.status != WorktreeStatus::Ready
            || provenance.runtime.sandbox_id != source.stop.runtime.sandbox_id.as_str()
            || provenance.runtime.generation != source.stop.runtime.generation
            || provenance.runtime.boot_id != source.stop.runtime.boot_id
            || provenance.runtime.home_identity != source.stop.runtime.home_identity
            || reopened_conversation != source.conversation_id
            || snapshot.agent.conversation.conversation_id.as_deref() != Some(reopened_conversation)
            || attachment.resume_conversation.as_deref() != Some(source.conversation_id.as_str())
            || accepted.next_incarnation == 0
            || agent.conversation.runtime_generation != Some(accepted.next_incarnation)
            || snapshot.row.get(PINNED_RESTART_DISPATCH) != Some(&pinned)
        {
            return Ok(TransitionOutcome::Superseded);
        }
        fence_restart_lineage(self, &snapshot, &lease.op_id, &mut tx)
            .await
            .map_err(stored_error)?;

        let persisted: layer2_core::sandbox::lifecycle::ActiveOpLease =
            mongodb::bson::deserialize_from_bson(
                snapshot
                    .row
                    .get("op_lease")
                    .cloned()
                    .ok_or(SandboxStoreError::Conflict)?,
            )
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        if persisted != *lease
            || snapshot.agent.operation_fence() > lease.op_fence
            || layer2_core::seconds_from_rfc3339(at)
                .zip(layer2_core::seconds_from_rfc3339(
                    &snapshot.agent.updated_at,
                ))
                .is_none_or(|(published, updated)| published < updated)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut ready = snapshot.agent.clone();
        ready
            .transition(AgentStatus::Ready, at.into(), None)
            .map_err(|_| SandboxStoreError::Conflict)?;
        ready.ready_at = Some(at.into());
        ready.hydrate_operation_fence(lease.op_fence);
        ready.work.cleanup_debt.clear();
        ready.work.settle(at.into());
        let fence = signed(lease.op_fence, "Restart fence").map_err(SandboxStoreError::Corrupt)?;
        let revision =
            signed(ready.revision, "published revision").map_err(SandboxStoreError::Corrupt)?;
        let mut fields = crate::store::agents::agent_replacement_fields(&ready)?;
        crate::store::agent_log_integrity::carry_integrity_for_revision(
            &snapshot.row,
            agent,
            &ready,
            &mut fields,
        )?;
        fields.insert(
            CONNECTION_FIELD,
            record_bson(attachment).map_err(SandboxStoreError::Corrupt)?,
        );
        let binding = snapshot
            .sandbox
            .runtime
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let runtime_attachment = doc! {
            "version": 1_i64,
            "runtime_id": &binding.runtime_id,
            "provision_generation": signed(provenance.runtime.generation, "provision generation")
                .map_err(SandboxStoreError::Corrupt)?,
            "boot_id": &provenance.runtime.boot_id,
            "rt_op_id": &response.receipt.rt_op_id,
            "authority_fence": fence,
            "conversation_id": reopened_conversation,
            "conversation_generation": signed(accepted.next_incarnation, "conversation generation")
                .map_err(SandboxStoreError::Corrupt)?,
            "stream_id": dispatch.stream_id.map(|id| id.to_string()),
        };
        fields.insert("runtime_attachment", &runtime_attachment);
        let receipt = record_bson(acknowledgement).map_err(SandboxStoreError::Corrupt)?;
        fields.insert("agent_restart_finality", receipt.clone());
        fields.insert(SETTLED_RESTART_DISPATCH, &pinned);
        let settled = doc! {"operation_id": &lease.op_id, "op_fence": fence, "observation_generation": revision};
        fields.insert("agent_settled_operation", &settled);
        let outcome = transition_with_fence_where(
            &self.agents, &mut tx, agent.id.as_str(), lease.op_fence, "restarting",
            doc! {
                "op_lease.op_id": &lease.op_id,
                "op_lease.owner_member": &lease.owner_member,
                "op_lease.phase": "executing",
                "revision": signed(agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
                ACTIVE_RESTART_FIELD: raw,
                PINNED_RESTART_DISPATCH: &pinned,
                "$expr": {"$and": [
                    {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                    {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
                ]},
            },
            doc! {"$set": fields, "$unset": {
                ACTIVE_RESTART_FIELD: "", DISPATCH_FIELD: "", PINNED_RESTART_DISPATCH: "",
                (ACTIVE_RESTART_STREAM): "",
                (ACTIVE_RESTART_RELAY_PREDECESSOR): "",
            }},
        ).await.map_err(guard_error)?;
        if outcome != TransitionOutcome::Applied {
            tx.abort_guarded().await.map_err(fail)?;
            return Ok(outcome);
        }

        append_in_transaction(
            self,
            &mut tx,
            &agent.sandbox_id,
            at.into(),
            SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id.clone(),
                from: AgentStatus::Restarting,
                to: AgentStatus::Ready,
            },
        )
        .await
        .map_err(|error| match error {
            TransactionEventError::Domain(error) => error,
            TransactionEventError::Driver(error) => fail(error),
        })?;
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed => Ok(TransitionOutcome::Applied),
            CommitOutcome::Unknown(_) => {
                let exact = self
                    .agents
                    .find_one(doc! {
                        "_id": agent.id.as_str(), "status": "ready",
                        "agent_settled_operation": settled, "agent_restart_finality": receipt,
                        "runtime_attachment": runtime_attachment,
                        SETTLED_RESTART_DISPATCH: pinned,
                    })
                    .read_concern(mongodb::options::ReadConcern::majority())
                    .await
                    .map_err(fail)?;
                if exact.is_some() {
                    Ok(TransitionOutcome::Applied)
                } else {
                    Err(SandboxStoreError::Unavailable(
                        "Restart Ready publication is unconfirmed".into(),
                    ))
                }
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => Err(fail(error)),
        }
    }
}
