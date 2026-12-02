//! Admit destructive Agent controls and seal the command lane in one transaction.

use super::restart_publication::RecordedRestart;
use super::*;
use crate::store::agent_commands::records::{CommandCutoff, CommandSettlementTarget, Interrupted};
use crate::store::agent_log_integrity::AppendCapacity;
use crate::store::agent_log_segments::{
    publication::{self, PublicationIdentity},
    transaction_scope::TransactionScope,
    writer_commit::{AggregateUpdate, PublicationInput},
};
use crate::store::sandbox_mongo::record_bson;
use cma_am_mongo_primitives::guarded::{lifecycle_admission_filter, GuardedWriteError};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    lifecycle::{
        admit, ActiveOpLease, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind,
    },
    AgentLogEntry, AgentLogKind, AgentStatus, FirstMessageDelivery, FirstMessageFailure,
};
use mongodb::bson::{Bson, Document};

mod workspace;

pub(super) async fn schedule(
    store: &MongoSandboxStore,
    request: ControlRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    let operation = ControlOperation::for_owner_request(request)?;
    let target = operation.request.target();
    let _writer = store
        .agent_writes
        .lock_until(
            &target.agent_id,
            tokio::time::Instant::now() + CONTROL_WRITER_WAIT,
        )
        .await
        .ok_or_else(|| {
            AgentControlStoreError::Unavailable("timed out waiting for the Agent writer".into())
        })?;
    for attempt in 0..CONTROL_ATTEMPTS {
        super::super::contention::backoff(attempt).await;
        let mut tx = store.client.start_session().await.map_err(unavailable)?;
        let mut scope = match TransactionScope::start(&mut tx).await {
            Ok(scope) => scope,
            Err(error) if is_transient(&error) => continue,
            Err(error) => return Err(unavailable(error)),
        };
        let admission = async {
            let current = scope.control_snapshot(store, target).await?;
            admit_control(store, &operation, &mut scope, current, false).await
        };
        let (result, recorded) = match admission.await {
            Ok(result) => result,
            Err(error) => {
                tx.abort_guarded().await.map_err(unavailable)?;
                match error {
                    ApplyError::Driver(error) if is_transient(&error) => continue,
                    ApplyError::Driver(error) => return Err(unavailable(error)),
                    ApplyError::Domain(error) => return Err(error),
                }
            }
        };
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed => return Ok(result),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(_) if matches!(result, AgentControlResult::Existing(_)) => {
                continue
            }
            CommitOutcome::Unknown(error) => {
                let operation_time = tx.operation_time().ok_or_else(|| unknown_control(&error))?;
                let store = store.clone();
                return wait_for_reconciliation("Agent control admission", async move {
                    reconcile_control(
                        &store,
                        &operation,
                        result.agent(),
                        &recorded,
                        operation_time,
                        error,
                    )
                    .await
                })
                .await
                .map_err(AgentControlStoreError::Unavailable)?;
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(AgentControlStoreError::Conflict)
}

fn admit_control<'a>(
    store: &'a MongoSandboxStore,
    operation: &'a ControlOperation,
    scope: &'a mut TransactionScope<'_>,
    current: ControlSnapshot,
    workspace_control: bool,
) -> BoxFuture<'a, Result<(AgentControlResult, Vec<RecordedRestart>), ApplyError>> {
    // Construct the control future outside its callers' poll frames. An
    // offline Delete can publish Agent history within Workspace removal.
    Box::pin(apply_control(
        store,
        operation,
        scope,
        current,
        workspace_control,
    ))
}

async fn apply_control(
    store: &MongoSandboxStore,
    operation: &ControlOperation,
    scope: &mut TransactionScope<'_>,
    current: ControlSnapshot,
    workspace_control: bool,
) -> Result<(AgentControlResult, Vec<RecordedRestart>), ApplyError> {
    let target = operation.request.target();
    let status = current.agent.status;
    let (kind, request_at, intent, reason) = match &operation.request {
        ControlRequest::Stop(request) => (
            MajorOpKind::StopAgent,
            &request.requested_at,
            AdmissionRequest::StopAgent(status),
            Some(&request.reason),
        ),
        ControlRequest::Delete(request) => (
            MajorOpKind::DeleteAgent,
            &request.requested_at,
            AdmissionRequest::DeleteAgent(status),
            None,
        ),
    };
    let decision =
        if workspace_control && kind == MajorOpKind::StopAgent && status == AgentStatus::Paused {
            AdmissionDecision::Preempt
        } else {
            admit(AdmissionState::new(current.sandbox.status), intent)
        };
    let retirement_replay = operation.request.replays_retirement_stop(&current);
    if decision == AdmissionDecision::Idempotent || retirement_replay {
        if kind == MajorOpKind::DeleteAgent {
            return Ok((AgentControlResult::Existing(current.agent), Vec::new()));
        }
        let recorded_reason = current
            .agent
            .requested_stop_reason
            .as_ref()
            .or(current.agent.stop_reason.as_ref());
        return if recorded_reason == reason || retirement_replay {
            Ok((AgentControlResult::Existing(current.agent), Vec::new()))
        } else {
            Err(ApplyError::Domain(
                AgentControlStoreError::StopReasonConflict,
            ))
        };
    }
    if !matches!(
        decision,
        AdmissionDecision::Admit | AdmissionDecision::Preempt
    ) {
        return Err(ApplyError::Domain(AgentControlStoreError::StatusConflict {
            status,
        }));
    }
    if status != target.expected_status || current.agent.revision != target.expected_revision {
        return Err(conflict());
    }

    let offline = if kind == MajorOpKind::DeleteAgent
        && current.sandbox.status == layer2_core::sandbox::SandboxStatus::Paused
    {
        Some(workspace::qualify_offline_delete(store, scope, &current, workspace_control).await?)
    } else {
        None
    };
    let (previous_fence, previous_lease) = control_predecessor(&current.row)?;
    let admitted_at = layer2_core::seconds_from_rfc3339(request_at)
        .and_then(|seconds| seconds.checked_mul(1000))
        .and_then(|millis| i64::try_from(millis).ok())
        .ok_or_else(conflict)?;
    let mut lease = ActiveOpLease::successor(
        previous_lease.as_ref(),
        operation.id().to_owned(),
        kind,
        CONTROL_UNCLAIMED.into(),
        admitted_at,
    )
    .ok_or_else(conflict)?;
    if let Some(previous_fence) = previous_fence {
        let successor = advance_fence(previous_fence)?;
        lease.op_fence = match previous_lease {
            Some(previous) => successor_fence(&current.row, &previous, successor)?,
            None => super::super::agent_control_lineage::settled_startup_authority(
                &current.row,
                previous_fence,
            )
            .map_err(ApplyError::Domain)?
            .map_or(Ok(successor), |authority| {
                advance_fence(authority.max(previous_fence))
            })?,
        };
    }
    // The admitting HTTP request reserves the operation, while shard-routed
    // workers own the first execution claim.
    lease.lease_until_ms = 0;

    let (mut next, mut logs) = seal_conversation(&current.agent, reason, request_at, &lease)?;
    if offline.is_some() && status == AgentStatus::Stopping {
        workspace::preserve_offline_stop(&current.agent, &mut next, request_at)?;
    }
    if current.agent.conversation.active_turn.is_some() {
        crate::store::agent_conversation_store::checkpoint::finish_published_text(
            &current.row,
            &current.agent,
            &mut next,
            &mut logs,
        )
        .map_err(storage_error)?;
    }
    let mut fields = agent_replacement_fields(&next).map_err(storage_error)?;
    fields.extend(
        operation
            .receipt_update(&next)
            .map_err(ApplyError::Domain)?,
    );
    fields.insert("op_lease", record_bson(&lease).map_err(corrupt)?);
    crate::store::agent_conversation_store::carry_checkpoint_fields(
        &current.row,
        &current.agent,
        &next,
        &mut fields,
    )
    .map_err(storage_error)?;
    let expected_status = current.row.get_str("status").map_err(|_| conflict())?;
    let filter = lifecycle_admission_filter(
        current.agent.id.as_str(),
        previous_fence,
        expected_status,
        doc! {
            "owner": current.agent.owner.as_str(),
            "sandbox_id": current.agent.sandbox_id.as_str(),
            "workspace_id": current.agent.workspace_id.as_str(),
            "worktree_id": current.agent.worktree_id.as_str(),
            "revision": signed(current.agent.revision, "Agent revision").map_err(corrupt)?,
            "op_lease": current.row.get("op_lease").cloned().unwrap_or(Bson::Null),
            "restart_rollback_reservation": current.row.get("restart_rollback_reservation").cloned()
                .unwrap_or_else(|| Bson::Document(doc! {"$exists": false})),
            "startup_purge_reservation": current.row.get("startup_purge_reservation").cloned()
                .unwrap_or_else(|| Bson::Document(doc! {"$exists": false})),
        },
    )
    .map_err(guard_error)?;
    let identity = PublicationIdentity {
        key: operation.id().to_owned(),
        fingerprint: publication::request_digest(&operation.request).map_err(storage_error)?,
        appended_at: request_at.clone(),
    };
    let recorded = restart_publication::record_in_scope(
        store,
        scope,
        &current.row,
        PublicationInput {
            operation: &identity,
            current: &current.agent,
            next: &next,
            logs: &logs,
            capacity: AppendCapacity::StopOrFailure,
            result_digest: publication::result_digest(&next).map_err(storage_error)?,
        },
        AggregateUpdate { filter, fields },
    )
    .await
    .map_err(restart_publication::PublicationError::into_control)?;
    scope
        .settle_agent_control_admission(store, &current, &next, &lease, request_at, admitted_at)
        .await?;
    let mut recorded = Vec::from_iter(recorded);
    if let Some(finality) = offline {
        let (deleted, history) = workspace::settle_offline_delete(
            store,
            scope,
            &next,
            &lease,
            finality,
            request_at,
            workspace_control,
        )
        .await?;
        recorded.push(history);
        next = deleted;
    }
    Ok((AgentControlResult::Scheduled(next), recorded))
}

pub(in crate::store) async fn settle_control_admission(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    current: &ControlSnapshot,
    next: &Agent,
    lease: &ActiveOpLease,
    request_at: &str,
    admitted_at: i64,
) -> Result<(), ApplyError> {
    fence_control_lineage(store, current, &lease.op_id, tx).await?;
    store
        .settle_unfinished(
            tx,
            CommandSettlementTarget {
                previous_agent: &current.agent,
                op_id: &lease.op_id,
                op_fence: lease.op_fence,
            },
            CommandCutoff {
                event_cursor: next.conversation.last_seq,
                at: request_at,
            },
            Interrupted,
        )
        .await
        .map_err(|error| match error {
            crate::store::agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
            crate::store::agent_commands::ApplyError::Domain(error) => corrupt(error.to_string()),
        })?;
    if lease.op_kind == MajorOpKind::DeleteAgent {
        return store
            .enqueue_agent_channel_unbind(tx, next, lease, admitted_at)
            .await
            .map_err(storage_error);
    }
    Ok(())
}

pub(super) fn successor_fence(
    row: &Document,
    previous: &ActiveOpLease,
    successor: u64,
) -> Result<u64, ApplyError> {
    let reservation = match previous.op_kind {
        MajorOpKind::StartAgent => row.get("startup_purge_reservation"),
        MajorOpKind::RestartAgent => row.get("restart_rollback_reservation").or_else(|| {
            row.get_document("agent_restart_rollback_finality")
                .ok()
                .and_then(|witness| witness.get("reservation"))
        }),
        _ => None,
    };
    let Some(reservation) = reservation else {
        return Ok(successor);
    };
    let reservation = reservation.as_document().ok_or_else(conflict)?;
    if reservation.get_str("operation_id").ok() != Some(previous.op_id.as_str()) {
        return Ok(successor);
    }
    let reserved = reservation
        .get_i64("authority_fence")
        .ok()
        .and_then(|fence| u64::try_from(fence).ok())
        .filter(|fence| *fence > 0)
        .ok_or_else(conflict)?;
    advance_fence(reserved.max(previous.op_fence))
}

fn control_predecessor(row: &Document) -> Result<(Option<u64>, Option<ActiveOpLease>), ApplyError> {
    let Some(value) = row.get("op_lease").filter(|value| **value != Bson::Null) else {
        return Ok((None, None));
    };
    let document = value.as_document().ok_or_else(conflict)?;
    let fence = document
        .get_i64("op_fence")
        .or_else(|_| document.get_i32("op_fence").map(i64::from))
        .ok()
        .and_then(|fence| u64::try_from(fence).ok())
        .filter(|fence| *fence > 0)
        .ok_or_else(conflict)?;
    if document.len() == 1 {
        return Ok((Some(fence), None));
    }
    let lease = mongodb::bson::deserialize_from_document::<ActiveOpLease>(document.clone())
        .map_err(|error| corrupt(error.to_string()))?;
    Ok((Some(fence), Some(lease)))
}

pub(in crate::store) fn seal_conversation(
    current: &Agent,
    reason: Option<&layer2_core::sandbox::AgentStopReason>,
    at: &String,
    lease: &ActiveOpLease,
) -> Result<(Agent, Vec<AgentLogEntry>), ApplyError> {
    let mut next = current.clone();
    next.status = match lease.op_kind {
        MajorOpKind::StopAgent => AgentStatus::Stopping,
        MajorOpKind::DeleteAgent => AgentStatus::Deleting,
        _ => return Err(conflict()),
    };
    next.requested_stop_reason = reason.cloned();
    next.updated_at.clone_from(at);
    next.revision = next.revision.checked_add(1).ok_or_else(conflict)?;
    next.work.settle(at.clone());
    next.hydrate_operation_lease(Some(lease.clone()));
    next.work.next_fence = lease.op_fence.checked_add(1).ok_or_else(conflict)?;
    next.conversation.turn_timeout = None;
    next.conversation.queued_messages.clear();
    if next
        .conversation
        .operation
        .as_ref()
        .is_some_and(layer2_core::sandbox::AgentOperationRecord::blocks_dispatch)
    {
        next.conversation.operation = None;
    }

    let mut events = Vec::new();
    events.extend(next.conversation.interrupt_active_turn());
    if let Some(first) = next
        .conversation
        .first_message
        .as_mut()
        .filter(|first| !first.is_terminal())
    {
        let result = if first.state == FirstMessageDelivery::Queued {
            first.fail_startup(at.clone())
        } else {
            FirstMessageFailure::new(
                "owner_stopped",
                "the Agent stopped before the first message completed",
                false,
                at,
            )
            .and_then(|failure| first.fail(failure))
        };
        result.map_err(|error| corrupt(error.to_string()))?;
        events.push(AgentLogKind::FirstMessageChanged {
            state: first.state,
            recovery_generation: first.recovery_generation,
        });
    }

    let logs = events
        .into_iter()
        .map(|kind| {
            next.conversation.last_seq = next
                .conversation
                .last_seq
                .checked_add(1)
                .ok_or_else(conflict)?;
            Ok(AgentLogEntry {
                agent_id: next.id.clone(),
                seq: next.conversation.last_seq,
                appended_at: at.clone(),
                kind,
            })
        })
        .collect::<Result<Vec<_>, ApplyError>>()?;
    Ok((next, logs))
}

fn guard_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(detail) => corrupt(detail),
    }
}

fn storage_error(error: SandboxStoreError) -> ApplyError {
    ApplyError::Domain(store_error(error))
}

fn corrupt(detail: String) -> ApplyError {
    ApplyError::Domain(AgentControlStoreError::Corrupt(detail))
}

fn conflict() -> ApplyError {
    ApplyError::Domain(AgentControlStoreError::Conflict)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_or_delete_raises_authority_above_a_dispatched_startup_purge() {
        let mut previous = ActiveOpLease::successor(
            None,
            "synthetic-start".into(),
            MajorOpKind::StartAgent,
            "test-worker".into(),
            1,
        )
        .unwrap();
        previous.op_fence = 7;
        let reserved = doc! {"startup_purge_reservation": {
            "operation_id": "synthetic-start", "authority_fence": 8i64,
        }};
        assert_eq!(successor_fence(&reserved, &previous, 8).ok(), Some(9));
        assert_eq!(successor_fence(&doc! {}, &previous, 8).ok(), Some(8));
        let invalid = doc! {"startup_purge_reservation": {
            "operation_id": "synthetic-start", "authority_fence": i64::MAX,
        }};
        assert!(successor_fence(&invalid, &previous, 8).is_err());
    }

    #[test]
    fn delete_after_failed_startup_advances_past_the_retained_receiver_fence() {
        let row = doc! {
            "op_lease": {"op_fence": 7i64},
            "agent_settled_operation": {"operation_id": "startup", "op_fence": 7i64},
            "startup_failure_receipt": {"reservation": {
                "operation_id": "startup", "write_fence": 7i64, "authority_fence": 8i64,
            }},
        };
        assert!(matches!(control_predecessor(&row), Ok((Some(7), None))));
        let authority = crate::store::agent_control_lineage::settled_startup_authority(&row, 7)
            .unwrap()
            .unwrap();
        assert_eq!(advance_fence(authority).ok(), Some(9));
    }
}
