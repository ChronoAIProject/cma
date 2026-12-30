use super::{
    evidence_rules::{
        audit_agent, audit_agent_query, audit_deferred, audit_dispatch_turn, audit_evidence_source,
        audit_legacy_evidence, audit_legacy_scan, audit_read_failure, audit_terminal_count,
        audit_terminal_turn, audit_undispatched, audit_verified_status, AuditEvidenceSource,
        AuditLogEvent, AuditReadError, AuditStatus, LegacyEvidence,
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
    // formal: blocked — MongoDB session reads and the existing asynchronous certified/legacy ports supply the evidence. | task_audit::evidence_rules::audit_agent_query | task_audit::evidence_rules::audit_agent | task_audit::evidence_rules::audit_evidence_source | task_audit::evidence_rules::audit_read_failure | task_audit::evidence_rules::audit_verified_status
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
    // formal: blocked — CommandEvidence::new decodes the canonical command fold; the plain dispatch rule returns the retained sequence or its exact default. | task_audit::evidence_rules::audit_dispatch_turn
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
}

// formal: blocked — The async log scanner feeds the existing CommandEvidence decoder; the rules fix completion, terminal multiplicity, and refusal precedence. | task_audit::evidence_rules::audit_legacy_scan | task_audit::evidence_rules::audit_legacy_evidence | task_audit::evidence_rules::audit_terminal_turn | task_audit::evidence_rules::audit_terminal_count | task_audit::rules::audit_counter_next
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
            let terminal = audit_terminal_turn(audit_log_event(&entry.kind));
            for fold in &mut folds {
                if let Some(evidence) = &mut fold.evidence {
                    update_count(
                        &mut fold.terminals,
                        audit_terminal_count(fold.turn_sequence, terminal),
                    );
                    if evidence.observe(&entry).is_err() {
                        fold.evidence = None;
                    }
                }
            }
            Ok(())
        })
        .await;
    let scan = audit_legacy_scan(scan)?;
    for ((index, command), fold) in commands.iter().zip(folds) {
        entries[*index].result = match audit_legacy_evidence(fold.evidence, scan, fold.terminals) {
            LegacyEvidence::Classify(label) => label,
            LegacyEvidence::Verify(evidence) => classify(&evidence, command, agent),
        };
    }
    Ok(())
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

// formal: blocked — The Conversation Domain CommandEvidence supplies the verified status. | task_audit::evidence_rules::audit_deferred | task_audit::evidence_rules::audit_verified_status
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
