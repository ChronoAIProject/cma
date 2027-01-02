//! Persisted marker retained for historical Restart teardown readback.

use super::{restart::ROLLBACK_STOP_FINALITY, restart_publication, ApplyError, ControlSnapshot};
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
use crate::store::agent_control_receipt::RESTART_PREDECESSOR_FIELD;
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    store::{
        AgentControlStoreError, AgentRestartAcceptance, AgentRuntimeLineage, AgentStopReceipt,
        SandboxStoreError,
    },
    Agent, AgentStatus, AgentStopReason,
};
use mongodb::bson::Document;
use serde::Deserialize;

pub(in crate::store) const TEARDOWN: &str = "control_restart_teardown_v1";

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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackReservation {
    operation_id: String,
    originating_fence: u64,
    write_fence: u64,
    authority_fence: u64,
    action_key: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RollbackStopFinality {
    reservation: RollbackReservation,
    receipt: DurableAgentControlReceipt,
    conversation_id: String,
    completed_at: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettledRestart {
    operation_id: String,
    op_fence: u64,
    observation_generation: u64,
}

/// Qualify the zero-process receipt issued at the higher rollback authority.
pub(in crate::store) fn read_rollback_stop_evidence(
    row: &Document,
    agent: &Agent,
) -> Result<Option<(AgentStopReceipt, DurableAgentControlReceipt)>, SandboxStoreError> {
    let Some(value) = row.get(ROLLBACK_STOP_FINALITY) else {
        return Ok(None);
    };
    let conflict = || SandboxStoreError::Conflict;
    let witness: RollbackStopFinality = mongodb::bson::deserialize_from_bson(value.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let lease: ActiveOpLease =
        mongodb::bson::deserialize_from_bson(row.get("op_lease").ok_or_else(conflict)?.clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let settled: SettledRestart = mongodb::bson::deserialize_from_bson(
        row.get("agent_settled_operation")
            .ok_or_else(conflict)?
            .clone(),
    )
    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let DurableAgentControlReceipt::Stop {
        provenance,
        response,
    } = &witness.receipt
    else {
        return Err(conflict());
    };
    let reservation = &witness.reservation;
    let runtime = &provenance.runtime;
    let action = lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key(restart_publication::RESTART_ROLLBACK_STOP);
    if agent.status != AgentStatus::Stopped
        || agent.stop_reason != Some(AgentStopReason::Owner)
        || agent.requested_stop_reason.is_some()
        || agent.operation_lease().is_some()
        || agent.operation_fence() != lease.op_fence
        || agent.stopped_at.as_deref() != Some(witness.completed_at.as_str())
        || layer2_core::seconds_from_rfc3339(&witness.completed_at).is_none()
        || witness.conversation_id.trim().is_empty()
        || agent.conversation.conversation_id.as_deref() != Some(witness.conversation_id.as_str())
        || lease.op_kind != MajorOpKind::RestartAgent
        || lease.phase != OpExecPhase::FencingRollback
        || lease.op_id.is_empty()
        || lease.originating_fence() == 0
        || reservation.operation_id != lease.op_id
        || reservation.originating_fence != lease.originating_fence()
        || reservation.write_fence < reservation.originating_fence
        || reservation.write_fence.checked_add(1) != Some(reservation.authority_fence)
        || reservation.authority_fence != lease.op_fence
        || reservation.action_key != action.as_str()
        || settled.operation_id != lease.op_id
        || settled.op_fence != lease.op_fence
        || settled.observation_generation == 0
        || settled.observation_generation > agent.revision
        || response.authority_fence != reservation.authority_fence
        || response.receipt.rt_op_id != action.as_str()
        || response.receipt.slot.as_str() != agent.id.as_str()
        || response.receipt.live_processes != 0
        || provenance.originating_fence != reservation.originating_fence
        || provenance.workspace_id.as_deref() != Some(agent.workspace_id.as_str())
        || runtime.sandbox_id != agent.sandbox_id.as_str()
        || runtime.generation == 0
        || runtime.boot_id.is_empty()
        || runtime.home_identity.is_empty()
    {
        return Err(conflict());
    }
    Ok(Some((
        AgentStopReceipt {
            agent_id: agent.id.clone(),
            workspace_id: agent.workspace_id.clone(),
            runtime: AgentRuntimeLineage {
                sandbox_id: agent.sandbox_id.clone(),
                generation: runtime.generation,
                boot_id: runtime.boot_id.clone(),
                home_identity: runtime.home_identity.clone(),
            },
            operation_id: lease.op_id,
            originating_fence: reservation.originating_fence,
            completed_at: witness.completed_at,
        },
        witness.receipt,
    )))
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

    // formal: blocked — Reserve the exact Restart rollback under the server clock, then confirm its original BSON and retained lease. | async MongoDB transaction and BSON | Apply the checked guard and lease update in one session and use the majority row after an uncertain commit. | store::sandbox_mongo_integration_tests::agent_transaction_tests::control_restart_tests::reservation_tests::restart_rollback_lost_reservation_reply_requires_exact_majority_witness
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
        use crate::sandbox::worker::fenced_timeout::RollbackCause;
        use crate::store::agent_control_attempt::{Body, Completion, Stage};
        use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
        use cma_core_store::operation_rules::restart_rollback_rules::{
            guard_fields, reservation_read, reservation_update, ReservationRead, ReservationUpdate,
            RollbackGuard,
        };
        use cma_operation_runner::fenced_timeout::restart_rollback_rules::{
            rollback_reservation, RollbackCause as ReservationCause, RollbackPhase,
            RollbackReservation,
        };
        use mongodb::bson::{doc, Bson};
        use restart_publication::{RESTART_ROLLBACK_RESERVATION, RESTART_ROLLBACK_STOP};

        let phase = match lease.phase {
            OpExecPhase::Executing => RollbackPhase::Executing,
            OpExecPhase::FencingRollback => RollbackPhase::FencingRollback,
        };
        let reservation_cause = cause.map(|cause| match cause {
            RollbackCause::Deadline => ReservationCause::Deadline,
            RollbackCause::EffectRefused => ReservationCause::EffectRefused,
            RollbackCause::CreateCredentialExpiry => ReservationCause::Other,
        });
        let (guard, initial) = match rollback_reservation(
            lease.op_kind == MajorOpKind::RestartAgent,
            phase,
            reservation_cause,
        ) {
            RollbackReservation::Deadline => (RollbackGuard::Deadline, true),
            RollbackReservation::Live => (RollbackGuard::Live, true),
            RollbackReservation::Resume => (RollbackGuard::Live, false),
            RollbackReservation::Refuse => return Err(SandboxStoreError::Conflict),
        };
        let fields = guard_fields(guard);
        let now = doc! {(fields.conversion): fields.clock};
        let live = doc! {(fields.live): [fields.expiry, &now]};
        let live = match fields.deadline_alternative {
            Some(operator) => {
                doc! {"$or": [live, doc! {(operator): [fields.expiry, fields.deadline]}]}
            }
            None => live,
        };
        let deadline = match fields.cutoff {
            Some((comparison, calculation, headroom)) => doc! {
                (comparison): [doc! {(calculation): [fields.deadline, headroom]}, now],
            },
            None => doc! {"$literal": true},
        };
        let higher =
            cma_operation_runner::fenced_timeout::restart_custody_rules::restart_rollback_fence(
                lease.op_fence,
            )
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
        let server_now = match reservation_update(initial, lease.lease_until_ms, None) {
            ReservationUpdate::ReadClock => {
                Some(self.sandbox_phases("restarting").server_time_ms().await?)
            }
            ReservationUpdate::Write { .. } => None,
        };
        let ReservationUpdate::Write {
            phase,
            until,
            extend,
        } = reservation_update(initial, lease.lease_until_ms, server_now)
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let mut update = doc! {
            "$set": {
                "op_lease.phase": phase,
                RESTART_ROLLBACK_RESERVATION: &reservation,
            },
        };
        let mut rollback_lease = lease.clone();
        if extend {
            update.insert("$max", doc! {"op_lease.lease_until_ms": until});
            rollback_lease.phase = OpExecPhase::FencingRollback;
            rollback_lease.lease_until_ms = until;
        }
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
            Completion::Unknown {
                write: (),
                operation_time,
                ..
            } => {
                let unconfirmed = || {
                    SandboxStoreError::Unavailable(
                        "Restart rollback reservation is unconfirmed".into(),
                    )
                };
                let expected = Bson::Document(reservation);
                let ReservationRead::Read {
                    agent,
                    fence,
                    operation,
                    phase,
                    reservation: witness,
                } = reservation_read(
                    agent.id.as_str(),
                    fence,
                    &lease.op_id,
                    &expected,
                    None,
                    Bson::eq,
                    None::<&ActiveOpLease>,
                )
                else {
                    return Err(SandboxStoreError::Conflict);
                };
                let stored = cma_kit_mongo::guarded::read_after_unknown_commit(
                    &self.client,
                    &self.agents,
                    operation_time,
                    doc! {
                        "_id": agent,
                        "op_lease.op_fence": fence,
                        "op_lease.op_id": operation,
                        "op_lease.phase": phase,
                        RESTART_ROLLBACK_RESERVATION: witness.clone(),
                    },
                    std::time::Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS),
                )
                .await
                .map_err(restart_publication::rollback_db_error)?;
                let observed = stored
                    .as_ref()
                    .and_then(|row| row.get(RESTART_ROLLBACK_RESERVATION));
                let plan = reservation_read(
                    agent,
                    fence,
                    operation,
                    witness,
                    Some(observed),
                    Bson::eq,
                    None::<&ActiveOpLease>,
                );
                match (plan, stored.as_ref()) {
                    (ReservationRead::DecodeLease, Some(row)) => {
                        let stored_lease: ActiveOpLease = mongodb::bson::deserialize_from_bson(
                            row.get("op_lease")
                                .cloned()
                                .ok_or(SandboxStoreError::Conflict)?,
                        )
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                        match reservation_read(
                            agent,
                            fence,
                            operation,
                            witness,
                            Some(observed),
                            Bson::eq,
                            Some(&stored_lease),
                        ) {
                            ReservationRead::Applied(held) => {
                                Ok((TransitionOutcome::Applied, Some(held.clone())))
                            }
                            _ => Err(SandboxStoreError::Conflict),
                        }
                    }
                    _ => Err(unconfirmed()),
                }
            }
        }
    }
}
