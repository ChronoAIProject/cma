//! Read-only integrity proof for public log readers and complete assessments.
use super::{
    disclosure, notes_quarantine, proof_result, read_only_summary, read_only_summary_budgeted,
    rules::{agent_unchanged, reads_legacy},
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_storage::scan_telemetry::ScanCaller;
use crate::{
    agent_log_reader_rules::creation_lineage,
    agent_log_segments::{
        preview_budget::PreviewBudget, read_format, read_observation::ReadPort,
        reads::creation_location, TransactionLogError,
    },
    agent_log_storage::{
        activation_telemetry::{record, Event},
        agent_log_document,
        summary::LogSummary,
        QUARANTINE_FIELD,
    },
};
use layer2_core::{
    ids::{AgentId, WorkspaceId, WorktreeId},
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
};
use mongodb::{bson::Document, ClientSession};

/// Complete assessment inside the caller's transaction. Retain the shared
/// quarantine/metadata/tail proof and creation lineage without audit side effects.
// formal: core — Assess the unchanged Agent: its trusted prefix first, then every row. | BSON and MongoDB driver | Compare the stored Agent with agent_unchanged before the proof, and check the creation event during the scan. | agent_log_storage::legacy_proof::rules::agent_unchanged
pub async fn scan_complete_log_with_session<A: Sync, P: ReadPort>(
    caller: ScanCaller,
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<LogSummary, TransactionLogError> {
    let row = agent_log_document(store.agents, agent.id.as_str(), false)
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or(SandboxStoreError::NotFound)?;
    let stored = P::read_agent(&row)?;
    if !agent_unchanged(&stored, agent, <Agent as PartialEq>::eq) {
        return Err(SandboxStoreError::Conflict.into());
    }
    read_only_summary(store, agent, &row, session, false).await?;
    let head = (&agent.id, agent.conversation.last_seq);
    let visit = |entry: AgentLogEntry| check_creation(agent, &entry);
    Box::pin(store.scan(caller, head, session, (false, false), visit)).await
}

#[doc(hidden)]
// formal: core — Check a row against the lineage of its Agent. | agent_log_reader_rules::creation_lineage
pub fn check_creation(agent: &Agent, entry: &AgentLogEntry) -> Result<(), SandboxStoreError> {
    check_creation_in(entry, &agent.workspace_id, agent.creation_worktree_id())
}

// formal: core — Bind the creation event to the Workspace and creation Worktree of its Agent. | layer2_core AgentLogKind | Every other event passes unchanged. | agent_log_reader_rules::creation_lineage
pub fn check_creation_in(
    entry: &AgentLogEntry,
    expected_workspace: &WorkspaceId,
    expected_worktree: &WorktreeId,
) -> Result<(), SandboxStoreError> {
    if let Some((workspace, worktree)) = creation_location(&entry.kind) {
        if !creation_lineage(
            entry.seq,
            workspace,
            worktree,
            expected_workspace.as_str(),
            expected_worktree.as_str(),
        ) {
            return Err(SandboxStoreError::Corrupt(
                "Agent creation log lineage does not match".into(),
            ));
        }
    }
    Ok(())
}

/// Retain the validated Agent for a caller's read-only complete fallback. This
/// avoids rereading the envelope or invoking the writer/audit quarantine path.
/// Use the supplied snapshot for every query. Absence is distinct from legacy
/// or disabled evidence. Corruption remains an error but never initiates repair,
/// quarantine, an audit, or a transaction operation from a public read.
// formal: core — Prove a legacy log and refuse a segmented one before its proof is read. | BSON and MongoDB driver | Decode the stored Agent before its format, on the supplied snapshot. | agent_log_storage::legacy_proof::rules::reads_legacy
pub async fn read_proven_agent<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent_id: &AgentId,
    session: &mut ClientSession,
) -> Result<Option<(Agent, bool)>, SandboxStoreError> {
    let row = agent_log_document(store.agents, agent_id.as_str(), true)
        .session(&mut *session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let Some(row) = row else {
        return Ok(None);
    };
    let agent = P::read_agent(&row)?;
    if !reads_legacy(read_format(&row)?.as_ref()) {
        return Err(SandboxStoreError::Unavailable(
            "segmented history requires a bounded reader".into(),
        ));
    }
    let prefix_proved = legacy_proof(store, &agent, &row, session).await?;
    Ok(Some((agent, prefix_proved)))
}

// formal: core — Prove the prefix on the caller's snapshot. | agent_log_storage::legacy_proof::rules::disclosure
pub async fn legacy_proof<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<bool, SandboxStoreError> {
    legacy_proof_for_context(store, agent, row, session, true).await
}

// formal: core — Trust the prefix only when it is proved and the Agent has bounded reads. | MongoDB driver | Count a quarantined Agent before its proof is read, and report a driver error as unavailable. | agent_log_storage::legacy_proof::rules::disclosure
pub async fn legacy_proof_for_context<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<bool, SandboxStoreError> {
    let bounded = store.bounded_log_enabled(&agent.id);
    if notes_quarantine(bounded, row.contains_key(QUARANTINE_FIELD)) {
        record(Event::Quarantined);
    }
    let proof = read_only_summary(store, agent, row, session, snapshot).await;
    let prefix_proved = disclosure(bounded, proof_result(&proof)).summary;
    match proof {
        Ok(_) => Ok(prefix_proved),
        Err(TransactionLogError::Domain(error)) => Err(error),
        Err(TransactionLogError::Driver(error)) => {
            Err(SandboxStoreError::Unavailable(error.to_string()))
        }
    }
}

// formal: core — Check the prefix within the caller's preview budget. | agent_log_storage::legacy_proof::rules::prefix_admission
pub async fn preview_legacy_proof<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    budget: &mut PreviewBudget<P>,
) -> Result<(), TransactionLogError> {
    read_only_summary_budgeted(store, agent, row, session, true, Some(budget))
        .await
        .map(|_| ())
}
