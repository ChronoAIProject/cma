//! Persisted marker retained for historical Restart teardown readback.

use super::{restart_publication, ApplyError, ControlSnapshot};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::store::agent_control_receipt::{stop_parts, RESTART_PREDECESSOR_FIELD};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{AgentControlStoreError, AgentRestartAcceptance, AgentStopReceipt, SandboxStoreError},
    Agent, AgentStatus, AgentStopReason,
};
use mongodb::bson::Document;

pub(in crate::store) use cma_core_store::agent_restart_work::TEARDOWN_FIELD as TEARDOWN;

/// Delete retains the verified closure that preceded an unfinished Restart.
pub(super) fn preserve_closed_stop(
    current: &ControlSnapshot,
    previous: Option<&ActiveOpLease>,
    next: &mut Agent,
) -> Result<(), ApplyError> {
    if current.agent.status != AgentStatus::Restarting || next.status != AgentStatus::Deleting {
        return Ok(());
    }
    let conflict = || ApplyError::Domain(AgentControlStoreError::Conflict);
    let lease = previous.ok_or_else(conflict)?;
    let acceptance: AgentRestartAcceptance = mongodb::bson::deserialize_from_document(
        current
            .row
            .get_document(super::restart::ACTIVE_RESTART_FIELD)
            .map_err(|_| conflict())?
            .clone(),
    )
    .map_err(|_| conflict())?;
    let source =
        super::restart::qualified_restart_source(&current.row, &current.agent, lease, &acceptance)
            .ok_or_else(conflict)?;
    let predecessor = current
        .row
        .get_document(RESTART_PREDECESSOR_FIELD)
        .map_err(|_| conflict())?;
    let stopped_at = predecessor.get_str("stopped_at").map_err(|_| conflict())?;
    if stopped_at != source.stop.completed_at.as_str() {
        return Err(conflict());
    }
    next.stopped_at = Some(stopped_at.to_owned());
    next.stop_reason = Some(AgentStopReason::Owner);
    Ok(())
}

/// Qualify the zero-process receipt issued at the higher rollback authority.
pub(in crate::store) fn read_rollback_stop_evidence(
    row: &Document,
    agent: &Agent,
) -> Result<Option<(AgentStopReceipt, DurableAgentControlReceipt)>, SandboxStoreError> {
    cma_core_store::agent_stop_evidence::read_rollback_stop_evidence(row, agent, stop_parts)
}

impl crate::store::MongoSandboxStore {
    pub(crate) async fn reserve_scoped_restart_rollback(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: Option<crate::sandbox::worker::fenced_timeout::RollbackCause>,
    ) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, SandboxStoreError> {
        self.reserve_scoped_restart_rollback_lease(agent, lease, cause)
            .await
            .map(|(outcome, _)| outcome)
    }

    pub(crate) async fn reserve_scoped_restart_rollback_lease(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: Option<crate::sandbox::worker::fenced_timeout::RollbackCause>,
    ) -> Result<
        (
            cma_am_mongo_primitives::guarded::TransitionOutcome,
            Option<ActiveOpLease>,
        ),
        SandboxStoreError,
    > {
        use crate::sandbox::worker::fenced_timeout::{
            RollbackCause, RESTART_AGENT_ROLLBACK_HEADROOM_MS,
        };
        use crate::store::agent_control_attempt::{Body, Completion, Stage};
        use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
        use mongodb::bson::doc;
        use restart_publication::{RESTART_ROLLBACK_RESERVATION, RESTART_ROLLBACK_STOP};

        if lease.op_kind != MajorOpKind::RestartAgent {
            return Err(SandboxStoreError::Conflict);
        }
        let (live, deadline) = match (lease.phase, cause) {
            (OpExecPhase::Executing, Some(RollbackCause::Deadline)) => (
                doc! {"$or": [
                    {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                    {"$gte": ["$op_lease.lease_until_ms", "$op_lease.deadline_at_ms"]},
                ]},
                doc! {"$lte": [
                    {"$subtract": ["$op_lease.deadline_at_ms", RESTART_AGENT_ROLLBACK_HEADROOM_MS]},
                    {"$toLong": "$$NOW"},
                ]},
            ),
            (OpExecPhase::Executing, Some(RollbackCause::EffectRefused))
            | (OpExecPhase::FencingRollback, None) => (
                doc! {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                doc! {"$literal": true},
            ),
            _ => return Err(SandboxStoreError::Conflict),
        };
        let higher = lease
            .op_fence
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let fence =
            super::signed(lease.op_fence, "Restart fence").map_err(SandboxStoreError::Corrupt)?;
        let reservation = doc! {
            "operation_id": &lease.op_id,
            "originating_fence": super::signed(lease.originating_fence(), "original Restart fence")
                .map_err(SandboxStoreError::Corrupt)?,
            "write_fence": fence,
            "authority_fence": super::signed(higher, "Restart rollback authority")
                .map_err(SandboxStoreError::Corrupt)?,
            "action_key": lease
                .effect_keys(agent.id.as_str())
                .supervisor_operation_key(RESTART_ROLLBACK_STOP)
                .as_str(),
        };
        let mut predicate = doc! {
            "owner": agent.owner.as_str(),
            "sandbox_id": agent.sandbox_id.as_str(),
            "workspace_id": agent.workspace_id.as_str(),
            "worktree_id": agent.worktree_id.as_str(),
            "revision": super::signed(agent.revision, "Agent revision")
                .map_err(SandboxStoreError::Corrupt)?,
        };
        let lease_min = super::insert_renewed_lease_filter(&mut predicate, lease)?;
        predicate.insert("$expr", doc! {"$and": [live, deadline, lease_min]});
        let (update, rollback_lease) = if cause.is_some() {
            let server_now = self.sandbox_phases("restarting").server_time_ms().await?;
            let lease_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
                .map_err(|_| SandboxStoreError::Conflict)?;
            let rollback_until_ms = server_now
                .saturating_add(lease_ms)
                .max(lease.lease_until_ms);
            let mut next = lease.clone();
            next.phase = OpExecPhase::FencingRollback;
            next.lease_until_ms = rollback_until_ms;
            (
                doc! {
                    "$set": {
                        "op_lease.phase": "fencing_rollback",
                        RESTART_ROLLBACK_RESERVATION: &reservation,
                    },
                    "$max": {"op_lease.lease_until_ms": rollback_until_ms},
                },
                next,
            )
        } else {
            (
                doc! {
                    "$set": {
                        "op_lease.phase": "fencing_rollback",
                        RESTART_ROLLBACK_RESERVATION: &reservation,
                    },
                },
                lease.clone(),
            )
        };
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::RestartRollbackReserve,
                (self, agent, lease, &predicate, &update),
                |inputs, scope| {
                    let &(store, agent, lease, predicate, update) = inputs;
                    Box::pin(async move {
                        let tx = scope.release();
                        store.fence_agent_effect_transaction(&agent.id, tx).await?;
                        let result = transition_with_fence_where(
                            &store.agents,
                            tx,
                            agent.id.as_str(),
                            lease.op_fence,
                            "restarting",
                            predicate.clone(),
                            update.clone(),
                        )
                        .await?;
                        if result != TransitionOutcome::Applied {
                            return Ok(Body::Unchanged(result));
                        }
                        Ok(Body::Write(()))
                    })
                },
            )
            .await?;
        match completion {
            Completion::Unchanged(result) => Ok((result, None)),
            Completion::Committed(_) => Ok((TransitionOutcome::Applied, Some(rollback_lease))),
            Completion::Unknown { write: (), .. } => {
                let stored = self
                    .agents
                    .find_one(doc! {
                        "_id": agent.id.as_str(),
                        "op_lease.op_fence": fence,
                        "op_lease.op_id": &lease.op_id,
                        "op_lease.phase": "fencing_rollback",
                        RESTART_ROLLBACK_RESERVATION: reservation,
                    })
                    .read_concern(mongodb::options::ReadConcern::majority())
                    .await
                    .map_err(restart_publication::rollback_db_error)?;
                if let Some(row) = stored {
                    let stored_lease: ActiveOpLease = mongodb::bson::deserialize_from_bson(
                        row.get("op_lease")
                            .cloned()
                            .ok_or(SandboxStoreError::Conflict)?,
                    )
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                    Ok((TransitionOutcome::Applied, Some(stored_lease)))
                } else {
                    Err(SandboxStoreError::Unavailable(
                        "Restart rollback reservation is unconfirmed".into(),
                    ))
                }
            }
        }
    }
}
