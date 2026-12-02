use super::*;
use crate::store::{
    agent_log_integrity::{
        parse_integrity, prepare_append, scan_complete_log_with_policy,
        trusted_summary_and_tail_at_head, AppendCapacity, IntegrityFailurePolicy, LogSummary,
        SemanticCheckpoint, TransactionLogError, INTEGRITY_FIELD,
    },
    agent_log_segments::{
        capture::capture_transaction,
        publication::{self, PublicationIdentity},
        transaction_scope::TransactionScope,
        writer_commit::{publish_captured, AggregateUpdate, PublicationInput},
    },
    agent_log_telemetry::ScanCaller,
    sandbox_mongo::record_bson,
};
use cma_am_mongo_primitives::guarded::{lifecycle_admission_filter, FenceCheck, TransitionOutcome};
use layer2_core::sandbox::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    AgentLogEntry, AgentLogKind, AgentStatus, TypedFailure,
};
use mongodb::{
    bson::{Bson, Document, RawDocumentBuf},
    options::ReadConcern,
    ClientSession,
};
use std::time::{Instant, UNIX_EPOCH};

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

        // The exact aggregate and current lease have been selected before any history read.
        let row = scope
            .find_one(&self.agents, filter.clone())
            .await
            .map_err(database_error)?
            .ok_or(SandboxStoreError::Conflict)?;
        let mut claimed = agent.clone();
        if !agent.operation_lease().is_some_and(|prior| {
            prior.op_id == lease.op_id
                && prior.op_kind == lease.op_kind
                && prior.originating_fence() == lease.originating_fence()
                && prior.op_fence <= lease.op_fence
        }) {
            return Ok(TransitionOutcome::Superseded);
        }
        claimed.hydrate_operation_lease(Some(lease.clone()));
        if crate::store::agents::read_agent(&row)? != claimed {
            return Ok(TransitionOutcome::Superseded);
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
                let captured = capture_transaction(self, agent, &mut scope)
                    .await
                    .map_err(log_error)?;
                if captured.latest_entry() != observed_tail {
                    return Err(SandboxStoreError::SequenceConflict);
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
                    self,
                    &mut scope,
                    &captured,
                    input,
                    AggregateUpdate { filter, fields },
                )
                .await
                .map_err(log_error)?;
                (scope.release(), Some(recorded), None, retry, published_seq)
            } else {
                let session = scope.release();
                let retained_marker = is_capacity_marker(observed_tail);
                let caller = if legacy_capacity_hint(agent, &row, &pending, retained_marker) {
                    ScanCaller::CapacitySettlement(lease.op_kind)
                } else {
                    ScanCaller::WorkerPublication(lease.op_kind)
                };
                let (summary, audited_at) = legacy_history(
                    self,
                    agent,
                    lease,
                    &row,
                    observed_tail,
                    caller,
                    logs.is_empty() || retained_marker,
                    session,
                )
                .await?;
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
                    ));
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
                    .map_err(database_error)?;
                if result.matched_count != 1 {
                    return Ok(TransitionOutcome::Superseded);
                }
                for document in prepared.documents {
                    self.agent_log
                        .clone_with_type::<RawDocumentBuf>()
                        .insert_one(document)
                        .session(&mut *session)
                        .await
                        .map_err(database_error)?;
                }
                (session, None, audited_at, retry, published_seq)
            };
        let published_tail = logs.last().or(observed_tail);
        self.fence_agent_effect_transaction(&agent.id, session)
            .await
            .map_err(crate::store::agent_ownership::FenceError::into_store)?;
        match commit_transaction(session).await {
            CommitOutcome::Committed => {
                if let Some(at) = audited_at {
                    self.retry_audits.record(&next, at);
                }
                Ok(TransitionOutcome::Applied)
            }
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
                    Some(recorded) => recorded.matches(self, &mut read).await?,
                    None => {
                        legacy_publication_matches(self, &next, &exact, published_tail, &mut read)
                            .await?
                    }
                };
                if crate::store::agents::read_agent(&exact)? == next && publication_matches {
                    if let Some(at) = audited_at {
                        self.retry_audits.record(&next, at);
                    }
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

fn retry_logs(
    agent: &Agent,
    next: &mut Agent,
    lease: &ActiveOpLease,
    observed_tail: Option<&AgentLogEntry>,
    failure_class: &str,
) -> Result<Vec<AgentLogEntry>, SandboxStoreError> {
    let same = observed_tail.is_some_and(|tail| {
        tail.agent_id == agent.id && tail.seq == agent.conversation.last_seq
            && matches!(&tail.kind, AgentLogKind::ControlOperationFailed {
                op_kind, op_id, originating_fence, failure,
            } if *op_kind == lease.op_kind && op_id == &lease.op_id
                && *originating_fence == lease.originating_fence() && failure.class == failure_class)
    });
    if same {
        return Ok(Vec::new());
    }
    let detail = match failure_class {
        layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD => {
            layer2_core::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD_DETAIL
        }
        layer2_core::sandbox::store::AGENT_RUNTIME_STARTUP_HOLD => {
            layer2_core::sandbox::store::AGENT_RUNTIME_STARTUP_HOLD_DETAIL
        }
        _ => "The cleanup receiver refused the numbered operation. Cleanup remains pending.",
    };
    next.conversation.last_seq = agent
        .conversation
        .last_seq
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    Ok(vec![AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: next.conversation.last_seq,
        appended_at: next.updated_at.clone(),
        kind: AgentLogKind::ControlOperationFailed {
            op_kind: lease.op_kind,
            op_id: lease.op_id.clone(),
            originating_fence: lease.originating_fence(),
            failure: TypedFailure {
                class: failure_class.into(),
                detail: detail.into(),
            },
        },
    }])
}

// The same guarded publication binds the normalized observed marker and its raw
// head hash. Any missing or changed witness requires a complete scan.
fn retained_retry_hash_matches(
    agent: &Agent,
    lease: &ActiveOpLease,
    row: &Document,
    observed: Option<&AgentLogEntry>,
) -> Result<bool, SandboxStoreError> {
    let (Some(tail), Ok(retry), Some(proof)) = (
        observed,
        row.get_document(RETRY_FIELD),
        parse_integrity(row).ok().flatten(),
    ) else {
        return Ok(false);
    };
    let sequence = signed(agent.conversation.last_seq, "retry sequence")
        .map_err(SandboxStoreError::Corrupt)?;
    Ok(
        retry.get_str("operation_id").ok() == Some(lease.op_id.as_str())
            && retry.get_i64("originating_fence").ok()
                == i64::try_from(lease.originating_fence()).ok()
            && retry.get_i64("published_tail_seq").ok() == Some(sequence)
            && retry.get("published_tail_digest")
                == Some(&Bson::Binary(publication::result_digest(tail)?))
            && retry
                .get_binary_generic("published_raw_tail_hash")
                .is_ok_and(|hash| hash.as_slice() == proof.head_hash)
            && proof.head_seq == agent.conversation.last_seq,
    )
}

async fn legacy_history(
    store: &MongoSandboxStore,
    agent: &Agent,
    lease: &ActiveOpLease,
    row: &Document,
    observed_tail: Option<&AgentLogEntry>,
    caller: ScanCaller,
    repeated: bool,
    session: &mut ClientSession,
) -> Result<(LogSummary, Option<Instant>), SandboxStoreError> {
    if repeated
        && store.bounded_close_retries
        && store.bounded_log_enabled(&agent.id)
        && store.retry_audits.recent(agent)
        && retained_retry_hash_matches(agent, lease, row, observed_tail)?
    {
        match trusted_summary_and_tail_at_head(store, agent, row, session).await {
            Ok(Some((summary, tail))) => {
                if tail.as_ref() != observed_tail {
                    return Err(SandboxStoreError::SequenceConflict);
                }
                return Ok((summary, None));
            }
            Ok(None) | Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_))) => {}
            Err(error) => return Err(log_error(error)),
        }
    }
    let mut entries = Vec::new();
    let summary = scan_complete_log_with_policy(
        caller,
        store,
        &agent.id,
        agent.conversation.last_seq,
        session,
        IntegrityFailurePolicy::Quarantine,
        |entry| {
            entries.push(entry);
            Ok(())
        },
    )
    .await
    .map_err(log_error)?;
    if entries.last() != observed_tail {
        return Err(SandboxStoreError::SequenceConflict);
    }
    let semantic = SemanticCheckpoint::from_entries(agent, &entries)?;
    if !semantic.valid {
        return Err(SandboxStoreError::Corrupt(
            "legacy retry history does not match Agent".into(),
        ));
    }
    Ok((summary.with_semantic(semantic), Some(Instant::now())))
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
