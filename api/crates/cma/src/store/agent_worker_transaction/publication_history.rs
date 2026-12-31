//! Same-snapshot proofs, periodic audits, and invocation-local conflict reuse.
use super::*;
use crate::store::agent_log_integrity::{
    trusted_summary, AppendCapacity, LogSummary, INTEGRITY_FIELD, NORMAL_AGENT_LOG_ENTRIES,
    QUARANTINE_FIELD,
};
use cma_core_store::agent_worker_transaction::retry_audit::telemetry::{
    self, CloseRetry, ReadDecision, Verification, WorkerStep,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::validate_agent_repeated_failure;
use layer2_core::sandbox::AgentLogKind;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Instant;

pub(super) struct History {
    pub(super) summary: LogSummary,
    pub(super) entries: Vec<AgentLogEntry>,
    pub(super) last: Option<AgentLogEntry>,
    caller: ScanCaller,
    audit_at: Option<Instant>,
    audit_recorded: AtomicBool,
}

impl History {
    pub(super) fn audited(&self) {
        // Conflict reuse can revisit semantic validation for this same scan.
        // Count its completed audit once, independently of commit certainty.
        if self.audit_at.is_some() && !self.audit_recorded.swap(true, Ordering::Relaxed) {
            telemetry::record(audit_step(self.caller), Verification::CompletedFull);
        }
    }
}

#[derive(Default)]
pub(super) struct AttemptHistory {
    validated: Option<(Agent, Vec<u8>, Arc<History>)>,
}

impl AttemptHistory {
    pub(super) fn committed(&self, store: &MongoSandboxStore) {
        if let Some((agent, _, history)) = &self.validated {
            if let Some(at) = history.audit_at {
                store.retry_audits.record(agent, at);
            }
        }
    }
}

fn audit_step(caller: ScanCaller) -> WorkerStep<'static> {
    let step = caller.worker_step();
    match caller {
        ScanCaller::CapacitySettlement(_) => WorkerStep::CapacitySettlement(step),
        _ => WorkerStep::Other(step),
    }
}

pub(super) struct Selection<'a> {
    pub ordinary: bool,
    pub repeated_marker: Option<&'a AgentLogEntry>,
    pub reconciles_connection: bool,
}

impl MongoSandboxStore {
    pub(crate) fn with_retry_single_marker(mut self, enabled: bool) -> Self {
        self.retry_single_marker_enabled = enabled;
        self
    }

    pub(crate) fn with_bounded_close_retries(mut self, enabled: bool) -> Self {
        self.bounded_close_retries = enabled;
        CloseRetry::initialize(enabled);
        self
    }
}

pub(super) async fn read(
    store: &MongoSandboxStore,
    current: &Agent,
    row: &Document,
    mutation: &AgentWorkMutation,
    selection: Selection<'_>,
    cache: &mut AttemptHistory,
    session: &mut mongodb::ClientSession,
) -> Result<Arc<History>, ApplyError> {
    let repeated = selection.repeated_marker.is_some();
    let needs_marker = agent_cleanup_capacity_retry(current, mutation) || repeated;
    let repeat = needs_marker && mutation.agent_logs.is_empty();
    let operation = publication_operation(row, &mutation.holder, mutation.fence);
    let settles_capacity = needs_marker && !repeated
        || cma_core_store::agent_worker_capacity::capacity_failure_evidence_matches(
            current, mutation, operation,
        );
    let caller = match (selection.reconciles_connection, operation) {
        (true, _) => ScanCaller::ConversationPublication,
        (false, Some(kind)) if settles_capacity => ScanCaller::CapacitySettlement(kind),
        (false, Some(kind)) => ScanCaller::WorkerPublication(kind),
        (false, None) => ScanCaller::Other,
    };
    let ordinary_append =
        selection.ordinary && !store.retry_single_marker_enabled && eligible(current, mutation);
    // Compare proposals before the switch and audit clock affect verification.
    // The retained marker still has to match in the existing snapshot check.
    let eligible_close_retry = selection.ordinary
        && caller == ScanCaller::WorkerPublication(MajorOpKind::StopAgent)
        && current.status == AgentStatus::Stopping
        && stop_lease(current, mutation).is_some()
        && (ordinary_append
            || selection.repeated_marker.is_some_and(|marker| {
                validate_agent_repeated_failure(current, mutation, marker, Some(marker)).is_ok()
            }));
    let selected = selection.ordinary
        && (eligible_close_retry || store.bounded_close_retries)
        && store.bounded_log_enabled(&current.id);
    let close_retry =
        eligible_close_retry.then(|| CloseRetry::observe(store.bounded_close_retries, selected));
    let bounded = store.bounded_close_retries && selected;
    let key = bounded.then(|| snapshot_key(row)).transpose()?;
    if let Some(key) = &key {
        if let Some((agent, proof, history)) = &cache.validated {
            if agent == current && proof == key && history.caller == caller {
                if repeat {
                    telemetry::record(audit_step(caller), Verification::SkippedConflictReuse);
                }
                telemetry::read(audit_step(caller), close_retry, ReadDecision::ConflictReuse);
                tracing::debug!(
                    operation = caller.worker_step(),
                    "Reused Agent history after aborted publication"
                );
                return Ok(Arc::clone(history));
            }
        }
    }
    cache.validated = None;
    let work = if matches!(caller, ScanCaller::CapacitySettlement(_)) {
        "capacity_settlement"
    } else if selection.reconciles_connection {
        "conversation_publication"
    } else {
        "worker_publication"
    };
    let history = layer2_core::diagnostic_context::DiagnosticContext::current()
        .with_worker(work)
        .with_phase(caller.worker_step())
        .scope(async {
            if bounded && (ordinary_append || repeat && store.retry_audits.recent(current)) {
                let proof =
                    Box::pin(trusted_summary(store, current, row, caller, session, false)).await;
                if proof.is_err() {
                    telemetry::read(audit_step(caller), close_retry, ReadDecision::ProofError);
                }
                if let Some(summary) = proof? {
                    let last = if needs_marker {
                        let result = last_entry(store, current, session).await;
                        if let (Err(_), Some(retry)) = (&result, close_retry) {
                            retry.verification(ReadDecision::ProofError);
                        }
                        result?
                    } else {
                        None
                    };
                    if repeat {
                        telemetry::record(audit_step(caller), Verification::SkippedProof);
                    }
                    let decision = if close_retry.is_some()
                        && repeated
                        && last.as_ref() != selection.repeated_marker
                    {
                        ReadDecision::MarkerConflict
                    } else {
                        ReadDecision::Proof
                    };
                    telemetry::read(audit_step(caller), close_retry, decision);
                    return Ok::<_, ApplyError>(History {
                        summary,
                        entries: vec![],
                        last,
                        caller,
                        audit_at: None,
                        audit_recorded: AtomicBool::new(false),
                    });
                }
                if repeat {
                    telemetry::fallback(audit_step(caller), current, row)
                        .map_err(ApplyError::Domain)?;
                }
                telemetry::read(audit_step(caller), close_retry, ReadDecision::ProofFallback);
            } else {
                telemetry::read(
                    audit_step(caller),
                    close_retry,
                    if !selection.ordinary || !repeat && !ordinary_append {
                        ReadDecision::FullRequired
                    } else if !store.bounded_close_retries {
                        ReadDecision::FlagDisabled
                    } else if !selected {
                        ReadDecision::CohortExcluded
                    } else {
                        ReadDecision::AuditDue
                    },
                );
            }
            // Audit age is process-local, so restart and eviction force a complete
            // verification. First failures, effects and untrusted proofs retain it.
            let audit_at = repeat.then(Instant::now);
            let mut entries = Vec::new();
            let mut last = None;
            let summary = Box::pin(scan_complete_log_with_session(
                caller,
                store,
                &current.id,
                current.conversation.last_seq,
                session,
                |entry| {
                    entries.push(entry.clone());
                    if needs_marker && entry.seq == current.conversation.last_seq {
                        last = Some(entry);
                    }
                    Ok(())
                },
            ))
            .await?;
            Ok(History {
                summary,
                entries,
                last,
                caller,
                audit_at,
                audit_recorded: AtomicBool::new(false),
            })
        })
        .await?;
    let history = Arc::new(history);
    if let Some(key) = key {
        cache.validated = Some((current.clone(), key, Arc::clone(&history)));
    }
    Ok(history)
}

// Attribution uses the persisted claim from the same transaction snapshot.
fn publication_operation(row: &Document, holder: &str, fence: u64) -> Option<MajorOpKind> {
    let lease: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").ok()?.clone())
            .ok()?;
    if lease.op_id.is_empty()
        || holder.is_empty()
        || lease.owner_member != holder
        || lease.op_fence != fence
        || lease.originating_fence() == 0
        || lease.originating_fence() > fence
    {
        return None;
    }
    match lease.op_kind {
        kind @ (MajorOpKind::StartAgent
        | MajorOpKind::Turn
        | MajorOpKind::StopAgent
        | MajorOpKind::RestartAgent
        | MajorOpKind::DeleteAgent) => Some(kind),
        _ => None,
    }
}

fn eligible(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    // This is selection, never mutation authority. The unchanged publication
    // validator and Agent CAS still fence lease, revision, work and identity.
    current.status == AgentStatus::Stopping
        && stop_lease(current, mutation)
            .is_some_and(|lease| mutation.agent.operation_lease() == Some(lease))
        && current.status == mutation.agent.status
        && current.conversation.last_seq < NORMAL_AGENT_LOG_ENTRIES
        && mutation.worktree.is_none()
        && mutation.sandbox_event.is_none()
        && publication_capacity(current, mutation) == AppendCapacity::Normal
        && matches!(
            mutation.agent_logs.as_slice(),
            [AgentLogKind::Historical { payload, .. }]
                if payload["type"].as_str() == Some("work_step_failed")
                    && payload["step"].as_str() == Some("close_process")
        )
}

fn stop_lease<'a>(current: &'a Agent, mutation: &AgentWorkMutation) -> Option<&'a ActiveOpLease> {
    current.operation_lease().filter(|lease| {
        lease.op_kind == MajorOpKind::StopAgent
            && lease.phase == OpExecPhase::Executing
            && lease.op_fence == mutation.fence
            && lease.owner_member == mutation.holder
    })
}

fn snapshot_key(row: &Document) -> Result<Vec<u8>, ApplyError> {
    let mut proof = Document::new();
    for field in [INTEGRITY_FIELD, QUARANTINE_FIELD, "op_lease"] {
        // Absence and BSON null are distinct: even a null quarantine blocks trust.
        if let Some(value) = row.get(field) {
            proof.insert(field, value.clone());
        }
    }
    proof
        .to_vec()
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))
}

async fn last_entry(
    store: &MongoSandboxStore,
    current: &Agent,
    session: &mut mongodb::ClientSession,
) -> Result<Option<AgentLogEntry>, ApplyError> {
    let mut read = crate::store::mongo_read_telemetry::Read::find(store.agent_log.name());
    let raw = store.agent_log.clone_with_type::<mongodb::bson::RawDocumentBuf>()
        .find_one(doc! {"_id": super::super::agent_log::log_id(&current.id, current.conversation.last_seq)})
        .session(session).await.map_err(ApplyError::Driver)?;
    if let Some(raw) = &raw {
        read.document(raw.as_bytes().len());
    }
    read.complete();
    raw.as_ref()
        .map(|raw| {
            let row = Document::try_from(raw).map_err(|error| {
                ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
            })?;
            super::super::agent_log::read_entry(&row).map_err(ApplyError::Domain)
        })
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn publication_labels_require_the_persisted_agent_operation_and_matching_claim() {
        let row = |kind| {
            let lease =
                ActiveOpLease::successor(None, "operation".into(), kind, "holder".into(), 0)
                    .unwrap();
            doc! {"op_lease": record_bson(&lease).unwrap()}
        };
        let stop = row(MajorOpKind::StopAgent);
        assert_eq!(
            publication_operation(&stop, "holder", 1),
            Some(MajorOpKind::StopAgent),
        );
        assert_eq!(publication_operation(&stop, "previous-holder", 1), None);
        assert_eq!(publication_operation(&stop, "holder", 2), None);
        assert_eq!(
            publication_operation(&row(MajorOpKind::PauseSandbox), "holder", 1),
            None,
        );
        let settled = doc! {"op_lease": {"op_fence": 1_i64}};
        assert_eq!(publication_operation(&settled, "holder", 1), None);
        assert_eq!(publication_operation(&Document::new(), "holder", 1), None);
    }
}
