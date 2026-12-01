use super::*;
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::AgentLogKind;

fn interrupts_turn(mutation: &AgentWorkMutation) -> bool {
    matches!(
        mutation.agent_logs.first(),
        Some(AgentLogKind::TurnInterrupted { .. })
    )
}

pub(super) fn fence_live_lease(filter: &mut Document, mutation: &AgentWorkMutation) {
    if interrupts_turn(mutation) {
        filter.insert(
            "$expr",
            doc! {
                "$gt": [
                    { "$dateFromString": {
                        "dateString": "$work_lease_expires_at", "onError": null, "onNull": null,
                    }},
                    "$$NOW",
                ],
            },
        );
    }
}

pub(super) async fn settle(
    store: &MongoSandboxStore,
    row: &Document,
    current: &Agent,
    mutation: &AgentWorkMutation,
    parents: Option<&AgentWorkPublicationParents>,
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    if !interrupts_turn(mutation) {
        return Ok(());
    }
    if parents.is_none()
        || !super::super::agent_control_receipt::has_owner_stop_receipt(row, current)
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    super::super::budget::settle_owner_stop(store, current, &mutation.appended_at, session)
        .await
        .map_err(|error| match error {
            super::super::agent_conversation_store::ApplyError::Domain(error) => {
                ApplyError::Domain(error)
            }
            super::super::agent_conversation_store::ApplyError::Driver(error) => {
                ApplyError::Driver(error)
            }
        })
}

impl MongoSandboxStore {
    /// The authenticated Stop effect runs before this transaction. Bind its
    /// receipt to the current Agent, hierarchy and worker lease as one write.
    pub(crate) async fn settle_scoped_owner_stop(
        &self,
        agent: &Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        acknowledgement: &crate::sandbox::agent_process_proof::DurableAgentControlReceipt,
        parents: &AgentWorkPublicationParents,
        completed_at: String,
    ) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, SandboxStoreError> {
        use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
        use crate::store::agent_control_lineage::{
            fence_control_lineage, load_control_snapshot, matches_retained_runtime, LineageError,
        };
        use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
        use cma_am_mongo_primitives::guarded::{
            check_fence, preempt_with_fence, transition_with_fence_where, FenceCheck,
            PreemptionOutcome, TransitionOutcome,
        };
        use layer2_core::sandbox::{
            lifecycle::{MajorOpKind, OpExecPhase},
            store::{AgentControlTarget, AgentRuntimeLineage, AgentWorkPublicationLineage},
            AgentStatus, AgentStopReason, SandboxEventKind, WorktreeStatus,
        };

        if lease.op_kind != MajorOpKind::StopAgent
            || lease.phase != OpExecPhase::Executing
            || agent.status != AgentStatus::Stopping
            || agent.requested_stop_reason != Some(AgentStopReason::Owner)
            || agent.conversation.active_turn.is_some()
            || parents.lineage != AgentWorkPublicationLineage::Authorized
        {
            return Err(SandboxStoreError::Conflict);
        }
        let DurableAgentControlReceipt::Stop {
            provenance,
            response,
        } = acknowledgement
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let effect = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("stop_agent");
        if provenance.runtime.sandbox_id != agent.sandbox_id.as_str()
            || provenance.workspace_id.as_deref() != Some(agent.workspace_id.as_str())
            || provenance.originating_fence != lease.originating_fence()
            || provenance.originating_fence == 0
            || provenance.originating_fence > lease.op_fence
            || response.authority_fence != lease.op_fence
            || response.receipt.rt_op_id != effect.as_str()
            || response.receipt.slot.as_str() != agent.id.as_str()
            || response.receipt.live_processes != 0
            || layer2_core::seconds_from_rfc3339(&completed_at).is_none()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut tx = self
            .client
            .start_session()
            .await
            .map_err(scoped_unavailable)?;
        start_transaction(&mut tx)
            .await
            .map_err(scoped_unavailable)?;
        match check_fence(&self.agents, &mut tx, agent.id.as_str(), lease.op_fence)
            .await
            .map_err(scoped_unavailable)?
        {
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
            FenceCheck::Current => {}
        }
        self.fence_agent_effect_transaction(&agent.id, &mut tx)
            .await
            .map_err(crate::store::agent_ownership::FenceError::into_store)?;
        let current = load_control_snapshot(self, &AgentControlTarget::from(agent), &mut tx, false)
            .await
            .map_err(|error| match error {
                LineageError::Driver(error) => scoped_unavailable(error),
                LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail),
                LineageError::Domain(_) => SandboxStoreError::Conflict,
            })?;
        if current.agent != *agent
            || current.sandbox.revision != parents.sandbox_revision
            || current.workspace.revision != parents.workspace_revision
            || current.worktree.revision != parents.worktree_revision
            || !matches_retained_runtime(
                &current.sandbox,
                &AgentRuntimeLineage {
                    sandbox_id: agent.sandbox_id.clone(),
                    generation: provenance.runtime.generation,
                    boot_id: provenance.runtime.boot_id.clone(),
                    home_identity: provenance.runtime.home_identity.clone(),
                },
            )
        {
            return Ok(TransitionOutcome::Superseded);
        }
        fence_control_lineage(self, &current, &lease.op_id, &mut tx)
            .await
            .map_err(|error| match error {
                LineageError::Driver(error) => scoped_unavailable(error),
                LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail),
                LineageError::Domain(_) => SandboxStoreError::Conflict,
            })?;
        let mut stopped = current.agent.clone();
        stopped.status = AgentStatus::Stopped;
        stopped.stop_reason = stopped.requested_stop_reason.take();
        stopped.stopped_at = Some(completed_at.clone());
        stopped.updated_at.clone_from(&completed_at);
        stopped.revision = stopped
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let mut fields = crate::store::agents::agent_replacement_fields(&stopped)?;
        crate::store::agent_log_integrity::carry_integrity_for_revision(
            &current.row,
            &current.agent,
            &stopped,
            &mut fields,
        )?;
        let settled = doc! {
            "operation_id": &lease.op_id,
            "op_fence": crate::store::sandbox_mongo::signed(lease.op_fence, "Stop operation fence").map_err(SandboxStoreError::Corrupt)?,
            "observation_generation": crate::store::sandbox_mongo::signed(stopped.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
        };
        fields.insert("agent_settled_operation", settled.clone());
        let finality = crate::store::sandbox_mongo::record_bson(acknowledgement)
            .map_err(SandboxStoreError::Corrupt)?;
        fields.insert("agent_stop_finality", &finality);
        let outcome = if agent.conversation.conversation_id.is_some() {
            self.publish_owner_stop_with_acknowledgement(
                &mut tx,
                agent,
                lease,
                acknowledgement,
                completed_at,
                fields,
            )
            .await
        } else {
            // Start can lose to Stop before it acquires a conversation to retain.
            let revision =
                crate::store::sandbox_mongo::signed(agent.revision, "Stopping Agent revision")
                    .map_err(SandboxStoreError::Corrupt)?;
            let custody = crate::store::sandbox_mongo::record_bson(lease)
                .map_err(SandboxStoreError::Corrupt)?;
            transition_with_fence_where(
                &self.agents,
                &mut tx,
                agent.id.as_str(),
                lease.op_fence,
                "stopping",
                doc! {
                    "revision": revision, "owner": agent.owner.as_str(),
                    "sandbox_id": agent.sandbox_id.as_str(),
                    "workspace_id": agent.workspace_id.as_str(),
                    "worktree_id": agent.worktree_id.as_str(), "op_lease": custody,
                    "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                },
                doc! {"$set": fields, "$unset": {"owner_stop_acknowledgement": ""}},
            )
            .await
        }
        .map_err(scoped_unavailable)?;
        if outcome != TransitionOutcome::Applied {
            tx.abort_guarded().await.map_err(scoped_unavailable)?;
            return Ok(outcome);
        }
        if current.worktree.status == WorktreeStatus::Creating {
            let mut worktree = current.worktree;
            worktree
                .transition(WorktreeStatus::Failed)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            let fields = crate::store::worktrees::worktree_replacement_fields(&worktree)?;
            let outcome = preempt_with_fence(
                &self.worktrees,
                &mut tx,
                worktree.id.as_str(),
                doc! {},
                doc! {"$set": fields},
            )
            .await
            .map_err(scoped_unavailable)?;
            if !matches!(outcome, PreemptionOutcome::Applied { .. }) {
                tx.abort_guarded().await.map_err(scoped_unavailable)?;
                return Ok(TransitionOutcome::Superseded);
            }
        }
        crate::store::sandbox_events::append_in_transaction(
            self,
            &mut tx,
            &agent.sandbox_id,
            stopped.updated_at.clone(),
            SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id.clone(),
                from: AgentStatus::Stopping,
                to: AgentStatus::Stopped,
            },
        )
        .await
        .map_err(|error| match error {
            crate::store::sandbox_events::TransactionEventError::Domain(error) => error,
            crate::store::sandbox_events::TransactionEventError::Driver(error) => {
                scoped_unavailable(error)
            }
        })?;
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed => Ok(TransitionOutcome::Applied),
            CommitOutcome::Unknown(_) => {
                let row = self
                    .agents
                    .find_one(doc! {
                        "_id": agent.id.as_str(),
                        "owner": agent.owner.as_str(),
                        "sandbox_id": agent.sandbox_id.as_str(),
                        "workspace_id": agent.workspace_id.as_str(),
                        "worktree_id": agent.worktree_id.as_str(),
                        "agent_settled_operation": settled,
                        "agent_stop_finality": finality,
                    })
                    .read_concern(mongodb::options::ReadConcern::majority())
                    .await
                    .map_err(scoped_unavailable)?;
                let recorded = row
                    .as_ref()
                    .map(crate::store::agents::read_agent)
                    .transpose()?;
                if recorded.as_ref() == Some(&stopped) {
                    return Ok(TransitionOutcome::Applied);
                }
                Err(SandboxStoreError::Unavailable(
                    "Stop settlement has no exact durable acknowledgement".into(),
                ))
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                Err(scoped_unavailable(error))
            }
        }
    }
}

fn scoped_unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
