use super::retry_history::{legacy_history, retry_logs};
use super::*;
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::{
    agent_log_integrity::{prepare_append, AppendCapacity, TransactionLogError, INTEGRITY_FIELD},
    agent_log_segments::{
        capture::capture_transaction,
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{publish_captured, AggregateUpdate, PublicationInput, Recorded},
    },
    agent_ownership::{
        admission::{store_deadline, AdmittedOpenError},
        FenceError,
    },
    sandbox_mongo::{record_bson, TRANSACTION_ATTEMPTS},
    transaction_terminal::with_member_permit,
};
use cma_am_mongo_primitives::guarded::{
    lifecycle_admission_filter, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    AgentLogEntry, AgentStatus,
};
use mongodb::{
    bson::{Bson, Document, RawDocumentBuf, Timestamp},
    options::ReadConcern,
    ClientSession,
};
use std::time::{Instant, UNIX_EPOCH};

enum RetryAttemptError {
    Transient,
    Store(SandboxStoreError),
}

impl From<SandboxStoreError> for RetryAttemptError {
    fn from(error: SandboxStoreError) -> Self {
        Self::Store(error)
    }
}

fn attempt_driver(error: mongodb::error::Error) -> RetryAttemptError {
    if is_transient(&error) {
        RetryAttemptError::Transient
    } else {
        RetryAttemptError::Store(database_error(error))
    }
}

fn attempt_log(error: TransactionLogError) -> RetryAttemptError {
    match error {
        TransactionLogError::Domain(error) => RetryAttemptError::Store(error),
        TransactionLogError::Driver(error) => attempt_driver(error),
    }
}

fn attempt_guard(error: GuardedWriteError) -> RetryAttemptError {
    match error {
        GuardedWriteError::Mongo(error) => attempt_driver(error),
        other => RetryAttemptError::Store(guard_error(other)),
    }
}

struct UnknownRetry {
    error: mongodb::error::Error,
    operation_time: Option<Timestamp>,
    next: Agent,
    lease_bson: Bson,
    next_revision: i64,
    retry: Document,
    published_seq: i64,
    recorded: Option<Recorded>,
    audited_at: Option<Instant>,
    published_tail: Option<AgentLogEntry>,
}

enum RetryStep {
    Done(TransitionOutcome),
    Retry,
    Unknown(Box<UnknownRetry>),
}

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
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let (mut session, admission) = match self
                .open_admitted_session(
                    Some(lease.owner_member.as_str()),
                    store_deadline(),
                    "agent_control_retry",
                )
                .await
            {
                Ok(opened) => opened,
                Err(AdmittedOpenError::Timeout) => {
                    return Err(SandboxStoreError::Unavailable(
                        "member write admission deadline exceeded".into(),
                    ))
                }
                Err(AdmittedOpenError::Driver(error)) if is_transient(&error) => continue,
                Err(AdmittedOpenError::Driver(error)) => return Err(database_error(error)),
            };
            let step = with_member_permit(admission, async {
                match self
                    .retry_scoped_agent_control_attempt(
                        &mut session,
                        agent,
                        lease,
                        observed_tail,
                        failure_class,
                        base_delay,
                    )
                    .await
                {
                    Ok(step) => Ok(step),
                    Err(RetryAttemptError::Transient) => {
                        let _ = session.abort_guarded().await;
                        Ok(RetryStep::Retry)
                    }
                    Err(RetryAttemptError::Store(error)) => {
                        let _ = session.abort_guarded().await;
                        Err(error)
                    }
                }
            })
            .await?;
            match step {
                RetryStep::Done(outcome) => return Ok(outcome),
                RetryStep::Retry => continue,
                RetryStep::Unknown(unknown) => {
                    let UnknownRetry {
                        error,
                        operation_time,
                        next,
                        lease_bson,
                        next_revision,
                        retry,
                        published_seq,
                        recorded,
                        audited_at,
                        published_tail,
                    } = *unknown;
                    let Some(at) = operation_time else {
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
                            "last_seq": published_seq, "record.conversation.last_seq": published_seq,
                        })
                        .session(&mut read)
                        .read_concern(ReadConcern::snapshot())
                        .await
                        .map_err(database_error)?;
                    let Some(exact) = exact else {
                        return Err(database_error(error));
                    };
                    let publication_matches = match recorded {
                        Some(recorded) => recorded.matches(self.logs(), &mut read).await?,
                        None => {
                            legacy_publication_matches(
                                self,
                                &next,
                                &exact,
                                published_tail.as_ref(),
                                &mut read,
                            )
                            .await?
                        }
                    };
                    return if crate::store::agents::read_agent(&exact)? == next
                        && publication_matches
                    {
                        if let Some(at) = audited_at {
                            self.retry_audits.record(&next, at);
                        }
                        Ok(TransitionOutcome::Applied)
                    } else {
                        Err(database_error(error))
                    };
                }
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    async fn retry_scoped_agent_control_attempt(
        &self,
        session: &mut ClientSession,
        agent: &Agent,
        lease: &ActiveOpLease,
        observed_tail: Option<&AgentLogEntry>,
        failure_class: &str,
        base_delay: Duration,
    ) -> Result<RetryStep, RetryAttemptError> {
        let mut scope = TransactionScope::start(session)
            .await
            .map_err(attempt_driver)?;
        match scope
            .check_lifecycle_fence(&self.agents, agent.id.as_str(), lease.op_fence)
            .await
            .map_err(attempt_guard)?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(RetryStep::Done(TransitionOutcome::StaleFence)),
            FenceCheck::Superseded => return Ok(RetryStep::Done(TransitionOutcome::Superseded)),
        }
        let lease_bson = record_bson(lease).map_err(SandboxStoreError::Corrupt)?;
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
        .map_err(attempt_guard)?;
        let Some(clock) = scope
            .find_projected(&self.agents, filter.clone(), doc! {"now": "$$NOW"})
            .await
            .map_err(attempt_driver)?
        else {
            return Ok(RetryStep::Done(TransitionOutcome::Superseded));
        };
        let now_ms = clock
            .get_datetime("now")
            .map_err(|_| SandboxStoreError::Corrupt("Agent retry clock is missing".into()))?
            .timestamp_millis();
        let now = u64::try_from(now_ms)
            .ok()
            .and_then(|millis| UNIX_EPOCH.checked_add(Duration::from_millis(millis)))
            .ok_or(SandboxStoreError::Conflict)?;

        // The exact aggregate and current lease have been selected before any history read.
        let row = scope
            .find_one(&self.agents, filter.clone())
            .await
            .map_err(attempt_driver)?
            .ok_or(SandboxStoreError::Conflict)?;
        let mut claimed = agent.clone();
        if !agent.operation_lease().is_some_and(|prior| {
            prior.op_id == lease.op_id
                && prior.op_kind == lease.op_kind
                && prior.originating_fence() == lease.originating_fence()
                && prior.op_fence <= lease.op_fence
        }) {
            return Ok(RetryStep::Done(TransitionOutcome::Superseded));
        }
        claimed.hydrate_operation_lease(Some(lease.clone()));
        if crate::store::agents::read_agent(&row)? != claimed {
            return Ok(RetryStep::Done(TransitionOutcome::Superseded));
        }
        let agent = &claimed;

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

        let mut logs = retry_logs(agent, &mut next, lease, observed_tail, failure_class)?;
        let pending = encode_retry_pending(agent, &logs)?;
        let next_revision =
            signed(next.revision, "Agent retry revision").map_err(SandboxStoreError::Corrupt)?;
        let (session, recorded, audited_at, retry, published_seq) =
            if crate::store::agent_log_segments::read_format(&row)?.is_some() {
                let captured = capture_transaction(self.logs(), agent, &mut scope)
                    .await
                    .map_err(attempt_log)?;
                if captured.latest_entry() != observed_tail {
                    return Err(SandboxStoreError::SequenceConflict.into());
                }
                let head = captured.active_head();
                let retained_marker = head.active_count > 0 && is_capacity_marker(observed_tail);
                let capacity = segmented_retry_capacity(head, &pending, retained_marker);
                if capacity == AppendCapacity::StopOrFailure {
                    select_capacity_marker(agent, &mut next, retained_marker, &mut logs);
                }
                let (retry, fields, published_seq) = retry_publication_fields(
                    agent,
                    &next,
                    lease,
                    &row,
                    observed_tail,
                    &logs,
                    failure_class,
                )?;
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
                    logs: &logs,
                    capacity,
                    result_digest: publication::result_digest(&retry)?,
                };
                let recorded = publish_captured(
                    self.logs(),
                    &mut scope,
                    &captured,
                    input,
                    AggregateUpdate { filter, fields },
                )
                .await
                .map_err(attempt_log)?;
                (scope.release(), Some(recorded), None, retry, published_seq)
            } else {
                let session = scope.release();
                let retained_marker = is_capacity_marker(observed_tail);
                let (summary, audited_at) =
                    legacy_history(self, agent, lease, &row, observed_tail, &pending, session)
                        .await
                        .map_err(attempt_log)?;
                let capacity = legacy_retry_capacity(&summary, &pending, retained_marker)?;
                if capacity == AppendCapacity::StopOrFailure {
                    select_capacity_marker(agent, &mut next, retained_marker, &mut logs);
                }
                let (mut retry, mut fields, published_seq) = retry_publication_fields(
                    agent,
                    &next,
                    lease,
                    &row,
                    observed_tail,
                    &logs,
                    failure_class,
                )?;
                let semantic = summary
                    .semantic()
                    .ok_or_else(|| {
                        SandboxStoreError::Corrupt(
                            "legacy retry proof has no semantic checkpoint".into(),
                        )
                    })?
                    .after_append(&logs, &next)?;
                if !semantic.valid {
                    return Err(SandboxStoreError::Corrupt(
                        "legacy retry history does not match Agent".into(),
                    )
                    .into());
                }
                let prepared =
                    prepare_append(agent, &summary, &logs, next.revision, semantic, capacity)?;
                retry.insert(
                    "published_raw_tail_hash",
                    prepared
                        .integrity
                        .get("head_hash")
                        .cloned()
                        .ok_or_else(|| {
                            SandboxStoreError::Corrupt("legacy retry head hash is missing".into())
                        })?,
                );
                fields.insert(RETRY_FIELD, &retry);
                fields.insert(INTEGRITY_FIELD, prepared.integrity);
                fields.insert("last_seq", published_seq);
                let filter = crate::store::work_schema::for_collection(&self.agents, filter);
                let result = self
                    .agents
                    .update_one(filter, doc! {"$set": fields})
                    .session(&mut *session)
                    .await
                    .map_err(attempt_driver)?;
                if result.matched_count != 1 {
                    return Ok(RetryStep::Done(TransitionOutcome::Superseded));
                }
                for document in prepared.documents {
                    self.agent_log
                        .clone_with_type::<RawDocumentBuf>()
                        .insert_one(document)
                        .session(&mut *session)
                        .await
                        .map_err(attempt_driver)?;
                }
                (session, None, audited_at, retry, published_seq)
            };
        let published_tail = logs.last().or(observed_tail).cloned();
        self.fence_agent_effect_transaction(&agent.id, session)
            .await
            .map_err(|error| match error {
                FenceError::Driver(error) => attempt_driver(error),
                FenceError::Domain(error) => RetryAttemptError::Store(error),
            })?;
        match commit_transaction(session).await {
            CommitOutcome::Committed => {
                if let Some(at) = audited_at {
                    self.retry_audits.record(&next, at);
                }
                Ok(RetryStep::Done(TransitionOutcome::Applied))
            }
            CommitOutcome::Unknown(error) => Ok(RetryStep::Unknown(Box::new(UnknownRetry {
                error,
                operation_time: session.operation_time(),
                next,
                lease_bson,
                next_revision,
                retry,
                published_seq,
                recorded,
                audited_at,
                published_tail,
            }))),
            CommitOutcome::Retry(_) => Ok(RetryStep::Retry),
            CommitOutcome::Failed(error) => Err(RetryAttemptError::Store(database_error(error))),
        }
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
