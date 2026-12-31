use super::{
    evidence_rules::{
        audit_agent, audit_agent_query, audit_deferred, audit_dispatch_turn, audit_evidence_source,
        audit_legacy_evidence, audit_legacy_scan, audit_observed_evidence, audit_read_failure,
        audit_terminal_count, audit_terminal_turn, audit_undispatched, audit_verified_status,
        AuditEvidenceSource, AuditLogEvent, AuditReadError, AuditStatus, LegacyEvidence,
        LegacyScan,
    },
    measure_evidence_read,
    report::update_count,
    Entry, EvidenceRead, Result,
};
use crate::CoreStore;
use layer2_core::{
    sandbox::{
        agent_io::{AdmittedAgentCommand, AgentResponseStatus, CommandEvidence},
        store::SandboxStoreError,
        Agent, AgentLogEntry, AgentLogKind,
    },
    AgentId,
};
use mongodb::{bson::Document, ClientSession};
use std::{future::Future, time::Duration};

/// The certified reader and report-only scanner reuse the original snapshot.
pub trait AuditEvidencePort: Sync {
    type Source: Send + Sync;

    fn decode_agent(&self, row: &Document) -> std::result::Result<Agent, SandboxStoreError>;

    fn read_source(
        &self,
        agent: &Agent,
        row: &Document,
        session: &mut ClientSession,
    ) -> impl Future<Output = std::result::Result<Option<Self::Source>, AuditReadError>> + Send;

    fn read_segmented(
        &self,
        source: &Self::Source,
        commands: &[(usize, AdmittedAgentCommand)],
        session: &mut ClientSession,
    ) -> impl Future<
        Output = std::result::Result<
            Vec<std::result::Result<CommandEvidence, AuditReadError>>,
            AuditReadError,
        >,
    > + Send;

    fn scan_legacy(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
        visit: impl FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
    ) -> impl Future<Output = std::result::Result<(), AuditReadError>> + Send;
}

// formal: no decision — Project the six unit status variants into the audit vocabulary.
fn audit_status(status: AgentResponseStatus) -> AuditStatus {
    match status {
        AgentResponseStatus::Queued => AuditStatus::Queued,
        AgentResponseStatus::InProgress => AuditStatus::InProgress,
        AgentResponseStatus::WaitingAction => AuditStatus::WaitingAction,
        AgentResponseStatus::Completed => AuditStatus::Completed,
        AgentResponseStatus::Failed => AuditStatus::Failed,
        AgentResponseStatus::Cancelled => AuditStatus::Cancelled,
    }
}

// formal: core — Project the command's actual status and optional receipt into the rule. | task_audit::evidence_rules::audit_undispatched
pub fn undispatched(command: &AdmittedAgentCommand) -> &'static str {
    audit_undispatched(audit_status(command.status), command.work.failure.is_some())
}

impl CoreStore {
    // formal: blocked — MongoDB session reads and the asynchronous certified and legacy ports supply the evidence; the evidence rules select its source and result. | task_audit::only_a_missing_certified_source_selects_the_legacy_scan
    pub async fn classify_audit_agent(
        &self,
        port: &impl AuditEvidencePort,
        agent_id: &AgentId,
        commands: &[(usize, AdmittedAgentCommand)],
        entries: &mut [Entry],
        session: &mut ClientSession,
    ) -> Result<()> {
        let query = audit_agent_query(agent_id.as_str());
        let mut filter = Document::new();
        filter.insert(query.field, query.id);
        let row = measure_evidence_read(
            EvidenceRead::Agent,
            self.agents()
                .find_one(filter)
                .max_time(Duration::from_millis(query.max_ms))
                .session(&mut *session),
        )
        .await
        .map_err(|_| "database")?;
        let set_all = |entries: &mut [Entry], classification| {
            for (index, _) in commands {
                entries[*index].result = classification;
            }
        };
        let decoded = row
            .as_ref()
            .map(|row| port.decode_agent(row).map(|agent| (agent, row)));
        let (agent, row) = match audit_agent(decoded) {
            Ok(observed) => observed,
            Err(classification) => {
                set_all(entries, classification);
                return Ok(());
            }
        };
        match audit_evidence_source(port.read_source(&agent, row, session).await)? {
            AuditEvidenceSource::Certified(source) => {
                let evidence = port
                    .read_segmented(&source, commands, session)
                    .await
                    .map_err(|_| "database")?;
                for ((index, command), result) in commands.iter().zip(evidence) {
                    entries[*index].result = match result {
                        Ok(evidence) => classify(&evidence, command, &agent),
                        Err(error) => audit_read_failure(error)?,
                    };
                }
            }
            AuditEvidenceSource::Legacy => {
                classify_legacy(port, &agent, commands, entries, session).await?;
            }
            AuditEvidenceSource::ClassifyAll(label) => set_all(entries, label),
        }
        Ok(())
    }
}

struct LegacyFold {
    turn_sequence: u64,
    terminals: u64,
    evidence: Option<CommandEvidence>,
}

impl LegacyFold {
    // formal: core — Start one fold with the retained dispatch turn. A command that CommandEvidence cannot decode has no evidence. | task_audit::evidence_rules::audit_dispatch_turn
    fn new(command: &AdmittedAgentCommand) -> Self {
        Self {
            turn_sequence: audit_dispatch_turn(
                command
                    .work
                    .dispatch
                    .as_ref()
                    .map(|dispatch| dispatch.turn_sequence),
            ),
            terminals: 0,
            evidence: CommandEvidence::new(command).ok(),
        }
    }

    // formal: core — Drop the evidence for good after its first refused row. | task_audit::evidence_rules::audit_observed_evidence
    fn observe(&mut self, entry: &AgentLogEntry, terminal: Option<u64>) {
        if let Some(mut evidence) = self.evidence.take() {
            self.count_terminal(terminal);
            let observed = evidence.observe(entry);
            self.evidence = audit_observed_evidence(Some(evidence), observed);
        }
    }

    // formal: core — Count a terminal row only for the dispatched turn. | task_audit::evidence_rules::audit_terminal_count
    fn count_terminal(&mut self, terminal: Option<u64>) {
        update_count(
            &mut self.terminals,
            audit_terminal_count(self.turn_sequence, terminal),
        );
    }
}

// formal: core — Fold one scan for every command. A driver error refuses the sample, and any other end goes to every fold. | task_audit::evidence_rules::audit_legacy_scan
async fn classify_legacy(
    port: &impl AuditEvidencePort,
    agent: &Agent,
    commands: &[(usize, AdmittedAgentCommand)],
    entries: &mut [Entry],
    session: &mut ClientSession,
) -> Result<()> {
    let mut folds: Vec<_> = commands
        .iter()
        .map(|(_, command)| LegacyFold::new(command))
        .collect();
    let scan = port
        .scan_legacy(agent, session, |entry| {
            observe_row(&mut folds, &entry);
            Ok(())
        })
        .await;
    let scan = audit_legacy_scan(scan)?;
    for ((index, command), fold) in commands.iter().zip(folds) {
        entries[*index].result = classify_fold(fold, scan, command, agent);
    }
    Ok(())
}

// formal: core — Give every fold the same row and the turn that the row ends. | task_audit::evidence_rules::audit_terminal_turn
fn observe_row(folds: &mut [LegacyFold], entry: &AgentLogEntry) {
    let terminal = audit_terminal_turn(audit_log_event(&entry.kind));
    for fold in folds {
        fold.observe(entry, terminal);
    }
}

// formal: core — Select the label of an unusable fold, or verify its retained evidence. | task_audit::evidence_rules::audit_legacy_evidence
fn classify_fold(
    fold: LegacyFold,
    scan: LegacyScan,
    command: &AdmittedAgentCommand,
    agent: &Agent,
) -> &'static str {
    match audit_legacy_evidence(fold.evidence, scan, fold.terminals) {
        LegacyEvidence::Classify(label) => label,
        LegacyEvidence::Verify(evidence) => classify(&evidence, command, agent),
    }
}

// formal: no decision — Project typed log kinds and their sequence fields into the audit vocabulary.
fn audit_log_event(kind: &AgentLogKind) -> AuditLogEvent {
    match kind {
        AgentLogKind::TurnCompleted { turn_sequence } => AuditLogEvent::Completed(*turn_sequence),
        AgentLogKind::TurnInterrupted { turn_sequence } => {
            AuditLogEvent::Interrupted(*turn_sequence)
        }
        AgentLogKind::TurnFailed { turn_sequence, .. } => AuditLogEvent::Failed(*turn_sequence),
        _ => AuditLogEvent::Other,
    }
}

// formal: core — Compare the status that CommandEvidence verifies with the durable status, after a deferred source. | task_audit::evidence_rules::audit_verified_status
fn classify(
    evidence: &CommandEvidence,
    command: &AdmittedAgentCommand,
    agent: &Agent,
) -> &'static str {
    if let Some(label) = audit_deferred(evidence.has_source_deferred()) {
        return label;
    }
    let observed = evidence
        .verified_status(command, agent)
        .ok()
        .map(audit_status);
    audit_verified_status(audit_status(command.status), observed)
}
