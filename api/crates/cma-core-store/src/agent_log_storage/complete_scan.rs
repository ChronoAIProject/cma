//! Explicit complete audit; all fallbacks keep caller accounting.

use super::{
    agent_log_document,
    scan::{self, CompleteScan},
    scan_options::ScanOptions,
    semantic_audit::{self, SemanticAuditTerminal},
    summary::LogSummary,
    INTEGRITY_HASH_BYTES,
};
use crate::{
    agent_log_reader_rules::creation_lineage,
    agent_log_segments::{read_format, read_observation::ReadPort, TransactionLogError},
    task_audit::{measure_evidence_read, EvidenceRead},
};
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
};
use mongodb::{bson::Document, ClientSession, Collection};

#[doc(hidden)]
#[path = "complete_scan_rules.rs"]
pub mod rules;

pub use rules::IntegrityFailurePolicy;
use rules::{quarantine_action, AuditStage, Failure};

pub struct CompleteScanOptions {
    pub snapshot: bool,
    pub failure_policy: IntegrityFailurePolicy,
}

pub trait CompleteLogAudit: SemanticAuditTerminal {
    type Observation: CompleteScan;

    fn agents(&self) -> &Collection<Document>;
    fn source(&self) -> &Collection<Document>;
    fn scan_options(&self, snapshot: bool) -> ScanOptions;
    fn batch_size(&self) -> Option<u32>;
    fn begin_scan(&self) -> Self::Observation;
    fn hash_head(&self) -> fn(&[u8]) -> [u8; INTEGRITY_HASH_BYTES];

    fn validate_summary<'a>(
        &'a self,
        agent: &'a Agent,
        row: &'a Document,
        session: &'a mut ClientSession,
        snapshot: bool,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>>;

    fn trusted_summary<'a>(
        &'a self,
        agent: &'a Agent,
        row: &'a Document,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<LogSummary>, TransactionLogError>>;
}

// formal: core — Project the original driver or domain refusal into the quarantine rule's classifier. | MongoDB error and Layer 2 store error | Name the three quarantine-eligible store refusals and keep every other error unclassified. | agent_log_storage::complete_scan::rules::quarantine_action
#[doc(hidden)]
pub fn quarantine_for(
    error: &TransactionLogError,
    policy: IntegrityFailurePolicy,
    stage: AuditStage,
) -> bool {
    quarantine_action(policy, scan_failure(error), stage)
}

// formal: blocked — Name one refusal for the quarantine rule. | MongoDB driver error and Layer 2 store error | Decided by rules::quarantine_action from this view. | agent_log_refusals::a_scan_and_an_audit_name_every_refusal
#[doc(hidden)]
pub fn scan_failure(error: &TransactionLogError) -> Failure {
    match error {
        TransactionLogError::Domain(SandboxStoreError::Corrupt(_)) => Failure::Corrupt,
        TransactionLogError::Domain(SandboxStoreError::SequenceConflict) => Failure::Conflict,
        TransactionLogError::Domain(SandboxStoreError::AgentLogCapacityExceeded) => {
            Failure::Capacity
        }
        _ => Failure::Other,
    }
}

// formal: core — Audit the supplied Agent snapshot before visiting its original log. | BSON, MongoDB driver and caller observer | Refuse a segmented Agent, prove the trusted prefix, and quarantine that prefix only under the caller's policy before the complete scan. | agent_log_storage::complete_scan::rules::quarantine_action
pub async fn complete<P: ReadPort, F>(
    port: &impl CompleteLogAudit,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    options: CompleteScanOptions,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let CompleteScanOptions {
        snapshot,
        failure_policy,
    } = options;
    let find = agent_log_document(port.agents(), agent_id.as_str(), snapshot);
    let row = measure_evidence_read(EvidenceRead::Agent, find.session(&mut *session))
        .await
        .map_err(TransactionLogError::Driver)?;
    let agent = row
        .as_ref()
        .map(P::read_agent)
        .transpose()
        .map_err(TransactionLogError::Domain)?;
    if let (Some(row), Some(agent)) = (row.as_ref(), agent.as_ref()) {
        if read_format(row)?.is_some() {
            // Legacy callers must migrate to the format-aware reader. Never
            // audit or quarantine a valid segmented prefix as an oversized v1 log.
            return Err(SandboxStoreError::Unavailable(
                "segmented history requires a bounded reader".into(),
            )
            .into());
        }
        let proof = port.validate_summary(agent, row, session, snapshot).await;
        if let Err(error) = proof {
            if quarantine_for(&error, failure_policy, AuditStage::TrustedPrefix) {
                port.abort(session).await;
                port.quarantine(row).await?;
            }
            return Err(error);
        }
    }
    scan_validated::<P, _>(
        port,
        (agent_id, last_seq),
        (agent.as_ref(), row.as_ref()),
        session,
        options,
        visit,
    )
    .await
}

/// Use one Agent snapshot for the trusted-prefix check and its complete audit fallback.
// formal: core — Use the trusted prefix or the original complete-audit fallback in order. | MongoDB driver and Layer 2 checkpoint | Return a trusted summary unchanged. Otherwise run the structural scan and the semantic audit on the same Agent row and session. | agent_log_storage::complete_scan::rules::quarantine_action
pub async fn publication_summary<P: ReadPort>(
    port: &impl CompleteLogAudit,
    agent: &Agent,
    row: &Document,
    session: &mut mongodb::ClientSession,
) -> Result<LogSummary, TransactionLogError> {
    if let Some(summary) = port.trusted_summary(agent, row, session).await? {
        return Ok(summary);
    }
    let mut entries = Vec::new();
    let summary = scan_validated::<P, _>(
        port,
        (&agent.id, agent.conversation.last_seq),
        (Some(agent), Some(row)),
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        |entry| {
            entries.push(entry);
            Ok(())
        },
    )
    .await?;
    let checkpoint =
        semantic_audit::audit_observed(port.agents(), port, agent, &entries, session, Some(row))
            .await?;
    Ok(summary.with_semantic(checkpoint))
}

// formal: core — Quarantine only a structural refusal under the caller's original policy. | BSON, MongoDB driver and visitor | Check the creation lineage before the visitor, remember a visitor refusal, and abort before the quarantine write. | agent_log_storage::complete_scan::rules::quarantine_action
async fn scan_validated<P: ReadPort, F>(
    port: &impl CompleteLogAudit,
    target: (&AgentId, u64),
    observed: (Option<&Agent>, Option<&Document>),
    session: &mut mongodb::ClientSession,
    options: CompleteScanOptions,
    mut visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let (agent_id, last_seq) = target;
    let (agent, row) = observed;
    let CompleteScanOptions {
        snapshot,
        failure_policy,
    } = options;
    let mut visitor_failed = false;
    let scan = async {
        scan::scan_rows::<_, _, P>(
            port.source(),
            agent_id,
            last_seq,
            session,
            port.scan_options(snapshot),
            port.batch_size(),
            false,
            port.begin_scan(),
            port.hash_head(),
            |entry| {
                if let (
                    Some(agent),
                    layer2_core::sandbox::AgentLogKind::Created {
                        workspace_id,
                        worktree_id,
                    },
                ) = (agent, &entry.kind)
                {
                    if !creation_lineage(
                        entry.seq,
                        workspace_id.as_str(),
                        worktree_id.as_str(),
                        agent.workspace_id.as_str(),
                        agent.creation_worktree_id().as_str(),
                    ) {
                        return Err(SandboxStoreError::Corrupt(
                            "Agent creation log lineage does not match".into(),
                        ));
                    }
                }
                let result = visit(entry);
                visitor_failed |= result.is_err();
                result
            },
        )
        .await
    };
    let result = measure_evidence_read(EvidenceRead::LegacyScan, scan).await;
    if let Err(ref error) = result {
        if quarantine_for(
            error,
            failure_policy,
            AuditStage::Structural { visitor_failed },
        ) {
            port.abort(session).await;
            if let Some(row) = row {
                port.quarantine(row).await?;
            }
        }
    }
    result
}
