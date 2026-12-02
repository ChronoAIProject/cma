//! Majority-durable Mongo execution for agent control plans.

use std::time::Duration;

use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlStoreError, AgentDeleteRequest, AgentStopRequest,
    SandboxStoreError,
};
use layer2_core::sandbox::Agent;
use mongodb::bson::doc;

pub(super) use super::agent_control_lineage::same_agent_incarnation;
use super::agent_control_lineage::{
    fence_control_lineage, load_control_snapshot, ControlSnapshot, LineageError,
};
use super::agent_control_receipt::{ControlOperation, ControlRequest};
use super::agent_log_integrity::carry_integrity_for_revision;
use super::agents::agent_replacement_fields;
use super::sandbox_mongo::{
    commit_transaction, is_transient, signed, start_transaction, wait_for_reconciliation,
    CommitOutcome, MongoSandboxStore, DOCUMENT_SCHEMA_VERSION,
};

const CONTROL_ATTEMPTS: usize = 8;
const CONTROL_WRITER_WAIT: Duration = Duration::from_secs(5);
pub(super) const CONTROL_UNCLAIMED: &str = "unclaimed";
pub(in crate::store) mod delete;
pub(super) mod restart;
pub(super) mod restart_cancel;
pub(super) mod restart_dispatch;
pub(super) mod restart_publication;
mod restart_receipt;
pub(super) mod restart_teardown;
pub(in crate::store) mod stop;
pub(super) use restart::schedule_restart;
pub(super) use restart_dispatch::{
    live_restart_expression as restart_live_lease_expression, load_restart_connection,
    load_restart_work, prepare_restart_dispatch,
};

mod retry {
    use super::*;
    use crate::store::{
        agent_log_integrity::{quarantine_row, AppendCapacity, TransactionLogError},
        agent_log_segments::{
            capture::{capture_transaction_for, CapturedFormat},
            publication::{self, PublicationIdentity},
            transaction_scope::TransactionScope,
            writer_commit::{publish_captured, AggregateUpdate, PublicationInput},
        },
        agent_log_telemetry::ScanCaller,
        sandbox_mongo::record_bson,
    };
    use cma_am_mongo_primitives::guarded::{
        lifecycle_admission_filter, FenceCheck, GuardedWriteError, TransitionOutcome,
    };
    use layer2_core::sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
        AgentLogEntry, AgentStatus,
    };
    use mongodb::{bson::Bson, options::ReadConcern};
    use std::time::UNIX_EPOCH;

    const RETRY_FIELD: &str = "agent_control_retry";

    impl MongoSandboxStore {
        #[cfg(test)]
        pub(crate) fn agent_control_retry_tail_digest(
            entry: &AgentLogEntry,
        ) -> Result<mongodb::bson::Binary, SandboxStoreError> {
            publication::result_digest(entry)
        }

        /// Persist a retry after a definite refusal or abort under the original operation.
        pub(crate) async fn retry_scoped_agent_control(
            &self,
            agent: &Agent,
            lease: &ActiveOpLease,
            observed_tail: Option<&AgentLogEntry>,
            failure_class: &str,
            base_delay: Duration,
        ) -> Result<TransitionOutcome, SandboxStoreError> {
            if !matches!(
                (agent.status, lease.op_kind),
                (AgentStatus::Stopping, MajorOpKind::StopAgent)
                    | (AgentStatus::Deleting, MajorOpKind::DeleteAgent)
            ) || lease.phase != OpExecPhase::Executing
                || lease.op_id.is_empty()
                || lease.originating_fence() == 0
                || lease.originating_fence() > lease.op_fence
                || !layer2_core::agent_ownership::execution_owner().is_some_and(|owner| {
                    owner.agent_id == agent.id
                        && owner.instance_id == lease.owner_member
                        && owner.epoch > 0
                })
                || failure_class.is_empty()
                || failure_class.len() > 96
                || !failure_class
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
            {
                return Err(SandboxStoreError::Conflict);
            }
            let mut session = self.client.start_session().await.map_err(database_error)?;
            let mut scope = TransactionScope::start(&mut session)
                .await
                .map_err(database_error)?;
            match scope
                .check_lifecycle_fence(&self.agents, agent.id.as_str(), lease.op_fence)
                .await
                .map_err(guard_error)?
            {
                FenceCheck::Current => {}
                FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
                FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
            }
            let lease_bson = record_bson(lease).map_err(SandboxStoreError::Corrupt)?;
            let fence = signed(lease.op_fence, "Agent control fence")
                .map_err(SandboxStoreError::Corrupt)?;
            let revision =
                signed(agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?;
            let sequence = signed(agent.conversation.last_seq, "Agent log sequence")
                .map_err(SandboxStoreError::Corrupt)?;
            let filter = lifecycle_admission_filter(
                agent.id.as_str(),
                Some(lease.op_fence),
                agent.status.name(),
                doc! {
                    "owner": agent.owner.as_str(), "op_lease": &lease_bson,
                    "revision": revision, "last_seq": sequence,
                    "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                },
            )
            .map_err(guard_error)?;
            let Some(clock) = scope
                .find_projected(&self.agents, filter.clone(), doc! {"now": "$$NOW"})
                .await
                .map_err(database_error)?
            else {
                return Ok(TransitionOutcome::Superseded);
            };
            let now_ms = clock
                .get_datetime("now")
                .map_err(|_| SandboxStoreError::Corrupt("Agent retry clock is missing".into()))?
                .timestamp_millis();
            let now = u64::try_from(now_ms)
                .ok()
                .and_then(|millis| UNIX_EPOCH.checked_add(Duration::from_millis(millis)))
                .ok_or(SandboxStoreError::Conflict)?;

            // Read history only after qualifying the lifecycle fence and exact live lease.
            let row = scope
                .find_one(&self.agents, filter.clone())
                .await
                .map_err(database_error)?
                .ok_or(SandboxStoreError::Conflict)?;
            let captured = match capture_transaction_for(
                self,
                agent,
                &mut scope,
                ScanCaller::CapacitySettlement(lease.op_kind),
            )
            .await
            {
                Err(TransactionLogError::Domain(SandboxStoreError::SequenceConflict))
                    if crate::store::agent_log_segments::read_format(&row)?.is_none()
                        && crate::store::agents::read_agent(&row)? == *agent =>
                {
                    scope
                        .release()
                        .abort_guarded()
                        .await
                        .map_err(database_error)?;
                    quarantine_row(self, &row).await.map_err(log_error)?;
                    return Err(SandboxStoreError::SequenceConflict);
                }
                result => result.map_err(log_error)?,
            };
            let captured_tail = captured.latest_entry();
            if captured_tail != observed_tail {
                return Err(SandboxStoreError::SequenceConflict);
            }
            let tail_digest = captured_tail.map(publication::result_digest).transpose()?;

            let mut next = agent.clone();
            let updated = layer2_core::seconds_from_rfc3339(&agent.updated_at)
                .and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
                .ok_or_else(|| SandboxStoreError::Corrupt("Agent update time is invalid".into()))?;
            let at = now.max(updated);
            let ready_at = at
                .checked_add(retry_delay(base_delay, agent.work.attempts))
                .ok_or(SandboxStoreError::Conflict)?;
            next.revision = agent
                .revision
                .checked_add(1)
                .ok_or(SandboxStoreError::Conflict)?;
            next.updated_at = layer2_core::rfc3339_at(at);
            next.work.ready_at = layer2_core::rfc3339_at(ready_at);
            next.work.attempts = agent.work.attempts.saturating_add(1);

            let next_revision = signed(next.revision, "Agent retry revision")
                .map_err(SandboxStoreError::Corrupt)?;
            let origin = signed(lease.originating_fence(), "Agent control origin")
                .map_err(SandboxStoreError::Corrupt)?;
            let retry = doc! {
                "operation_id": &lease.op_id, "originating_fence": origin, "write_fence": fence,
                "revision": next_revision, "tail_seq": sequence,
                "tail_digest": tail_digest.map(Bson::Binary), "failure_class": failure_class,
                "attempts": i64::from(next.work.attempts), "ready_at": &next.work.ready_at,
            };
            let mut fields = agent_replacement_fields(&next)?;
            fields.insert(RETRY_FIELD, &retry);
            crate::store::agent_conversation_store::carry_checkpoint_fields(
                &row,
                agent,
                &next,
                &mut fields,
            )?;
            let recorded = if captured.format() == CapturedFormat::Legacy {
                carry_integrity_for_revision(&row, agent, &next, &mut fields)?;
                let result = scope
                    .update_one(&self.agents, filter, doc! {"$set": fields})
                    .await
                    .map_err(database_error)?;
                if result.matched_count != 1 {
                    return Ok(TransitionOutcome::Superseded);
                }
                None
            } else {
                let operation = PublicationIdentity {
                    key: lease
                        .effect_keys(agent.id.as_str())
                        .supervisor_operation_key(&format!("retry_agent_control_{}", next.revision))
                        .to_string(),
                    fingerprint: publication::request_digest(&retry)?,
                    appended_at: next.updated_at.clone(),
                };
                let input = PublicationInput {
                    operation: &operation,
                    current: agent,
                    next: &next,
                    logs: &[],
                    capacity: AppendCapacity::Normal,
                    result_digest: publication::result_digest(&retry)?,
                };
                Some(
                    publish_captured(
                        self,
                        &mut scope,
                        &captured,
                        input,
                        AggregateUpdate { filter, fields },
                    )
                    .await
                    .map_err(log_error)?,
                )
            };
            let session = scope.release();
            self.fence_agent_effect_transaction(&agent.id, session)
                .await
                .map_err(crate::store::agent_ownership::FenceError::into_store)?;
            match commit_transaction(session).await {
                CommitOutcome::Committed => Ok(TransitionOutcome::Applied),
                CommitOutcome::Unknown(error) => {
                    let Some(at) = session.operation_time() else {
                        return Err(database_error(error));
                    };
                    let mut read = self
                        .client
                        .start_session()
                        .snapshot(true)
                        .snapshot_time(at)
                        .await
                        .map_err(database_error)?;
                    let exact = self
                        .agents
                        .find_one(doc! {
                            "_id": agent.id.as_str(), "owner": agent.owner.as_str(),
                            "op_lease": lease_bson, "status": agent.status.name(),
                            "revision": next_revision, "work_ready_at": &next.work.ready_at,
                            "record.work.ready_at": &next.work.ready_at, (RETRY_FIELD): retry,
                        })
                        .session(&mut read)
                        .read_concern(ReadConcern::snapshot())
                        .await
                        .map_err(database_error)?;
                    let publication_matches = match recorded {
                        Some(recorded) => recorded.matches(self, &mut read).await?,
                        None => true,
                    };
                    if exact.is_some() && publication_matches {
                        Ok(TransitionOutcome::Applied)
                    } else {
                        Err(database_error(error))
                    }
                }
                CommitOutcome::Retry(_) => Err(SandboxStoreError::Conflict),
                CommitOutcome::Failed(error) => Err(database_error(error)),
            }
        }
    }

    fn retry_delay(base: Duration, attempts: u32) -> Duration {
        let base = base.max(Duration::from_secs(1));
        base.saturating_mul(1_u32 << attempts.min(4))
            .min(Duration::from_secs(300).max(base))
    }

    fn database_error(error: mongodb::error::Error) -> SandboxStoreError {
        SandboxStoreError::Unavailable(error.to_string())
    }

    fn guard_error(error: GuardedWriteError) -> SandboxStoreError {
        match error {
            GuardedWriteError::Mongo(error) => database_error(error),
            GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
        }
    }

    fn log_error(error: TransactionLogError) -> SandboxStoreError {
        match error {
            TransactionLogError::Domain(error) => error,
            TransactionLogError::Driver(error) => database_error(error),
        }
    }

    #[cfg(test)]
    #[test]
    fn agent_control_retry_preserves_the_floor_and_cap() {
        let delay = |base, attempts| retry_delay(Duration::from_secs(base), attempts).as_secs();
        assert_eq!(delay(0, 0), 1);
        assert_eq!(delay(30, 0), 30);
        assert_eq!(delay(30, 3), 240);
        assert_eq!(delay(30, 4), 300);
        assert_eq!(delay(30, u32::MAX), 300);
        assert_eq!(delay(600, u32::MAX), 600);
        let parked = layer2_core::sandbox::work_retry::WORK_RETRY_PROBE_INTERVAL;
        assert_eq!(retry_delay(parked, 12), parked);
    }
}

pub(super) enum ApplyError {
    Domain(AgentControlStoreError),
    Driver(mongodb::error::Error),
}

impl From<LineageError> for ApplyError {
    fn from(error: LineageError) -> Self {
        match error {
            LineageError::Domain(error) => Self::Domain(error),
            LineageError::ReceiptCorrupt(detail) => {
                Self::Domain(AgentControlStoreError::Corrupt(detail))
            }
            LineageError::Driver(error) => Self::Driver(error),
        }
    }
}

pub(super) async fn schedule_stop(
    store: &MongoSandboxStore,
    request: AgentStopRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    stop::schedule(store, ControlRequest::Stop(request)).await
}

pub(super) async fn schedule_delete(
    store: &MongoSandboxStore,
    request: AgentDeleteRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    stop::schedule(store, ControlRequest::Delete(request)).await
}

async fn reconcile_control(
    store: &MongoSandboxStore,
    operation: &ControlOperation,
    expected: &Agent,
    recorded: &[restart_publication::RecordedRestart],
    snapshot_time: mongodb::bson::Timestamp,
    commit_error: mongodb::error::Error,
) -> Result<AgentControlResult, AgentControlStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(snapshot_time)
        .await
        .map_err(unavailable)?;
    let snapshot = load_control_snapshot(store, operation.request.target(), &mut session, true)
        .await
        .map_err(|error| reconciliation_error(error, &commit_error))?;
    if !control_snapshot_matches(operation, expected, &snapshot) {
        return Err(unknown_control(commit_error));
    }
    for recorded in recorded {
        recorded.verify(store, &mut session).await?;
    }
    Ok(AgentControlResult::Scheduled(snapshot.agent))
}

pub(super) fn control_snapshot_matches(
    operation: &ControlOperation,
    expected: &Agent,
    snapshot: &ControlSnapshot,
) -> bool {
    use layer2_core::sandbox::{
        lifecycle::{ActiveOpLease, MajorOpKind},
        AgentStatus,
    };

    let current = &snapshot.agent;
    let canonical_kind = match (&operation.request, expected.status) {
        (ControlRequest::Stop(_), AgentStatus::Stopping) => Some(MajorOpKind::StopAgent),
        (ControlRequest::Delete(_), AgentStatus::Deleting | AgentStatus::Deleted) => {
            Some(MajorOpKind::DeleteAgent)
        }
        _ => None,
    };
    if let Some(kind) = canonical_kind {
        let Ok(lease) = snapshot
            .row
            .get_document("op_lease")
            .cloned()
            .ok()
            .map(mongodb::bson::deserialize_from_document::<ActiveOpLease>)
            .transpose()
        else {
            return false;
        };
        let Some(lease) = lease else {
            return false;
        };
        let mut admission = expected.clone();
        let Some(revision) = operation.request.target().expected_revision.checked_add(1) else {
            return false;
        };
        admission.revision = revision;
        if current.status == AgentStatus::Deleted
            && !delete::has_settled_agent_delete(&snapshot.row, current)
        {
            return false;
        }
        return lease.op_id == operation.id()
            && lease.op_kind == kind
            && operation.was_recorded(&snapshot.receipts, &admission)
            && same_agent_incarnation(current, expected)
            && current.revision >= expected.revision
            && (current == expected
                || matches!(
                    (kind, current.status),
                    (MajorOpKind::StopAgent, AgentStatus::Stopped)
                        | (MajorOpKind::DeleteAgent, AgentStatus::Deleted)
                ));
    }
    operation.was_recorded(&snapshot.receipts, expected)
        && same_agent_incarnation(current, expected)
        && current.revision >= expected.revision
        && (current == expected || operation.request.durable_replay(current, expected))
}

fn store_error(error: SandboxStoreError) -> AgentControlStoreError {
    match error {
        SandboxStoreError::NotFound => AgentControlStoreError::NotFound,
        SandboxStoreError::Corrupt(detail) => AgentControlStoreError::Corrupt(detail),
        other => AgentControlStoreError::Unavailable(other.to_string()),
    }
}

fn unavailable(error: mongodb::error::Error) -> AgentControlStoreError {
    AgentControlStoreError::Unavailable(error.to_string())
}

pub(super) fn reconciliation_error(
    error: LineageError,
    commit_error: &mongodb::error::Error,
) -> AgentControlStoreError {
    match error {
        LineageError::ReceiptCorrupt(detail) => AgentControlStoreError::Corrupt(detail),
        LineageError::Domain(_) => unknown_control(commit_error),
        LineageError::Driver(error) => AgentControlStoreError::Unavailable(format!(
            "agent control commit remained unknown: {commit_error}; reconciliation failed: {error}"
        )),
    }
}

fn unknown_control(error: impl std::fmt::Display) -> AgentControlStoreError {
    AgentControlStoreError::Unavailable(format!("agent control commit remained unknown: {error}"))
}

fn advance_fence(fence: u64) -> Result<u64, ApplyError> {
    fence
        .checked_add(1)
        .filter(|next| i64::try_from(*next).is_ok())
        .ok_or(ApplyError::Domain(AgentControlStoreError::Conflict))
}
