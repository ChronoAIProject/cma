//! Read the evidence of an audited Agent through the lent log handles.
use super::{
    evidence::AuditEvidencePort,
    evidence_rules::{audit_evidence_failure, AuditReadError, StoredAuditFailure},
};
use crate::{
    agent_log_segments::{
        command_evidence::{self, EvidenceSource},
        log_store::AgentLogs,
        read_observation::ReadPort,
        TransactionLogError,
    },
    agent_log_storage::{
        complete_scan::{self, CompleteScanOptions, IntegrityFailurePolicy},
        scan_telemetry::ScanCaller,
    },
};
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, CommandEvidence},
    store::SandboxStoreError,
    Agent, AgentLogEntry,
};
use mongodb::{bson::Document, ClientSession};

type Read<T> = Result<T, AuditReadError>;

/// The certified reader of a segmented log, and the scan of every other log.
pub struct StoredEvidence<'a, A, P>(pub AgentLogs<'a, A, P>);

impl<A: Sync, P: ReadPort> AuditEvidencePort for StoredEvidence<'_, A, P> {
    type Source = EvidenceSource;

    // formal: no decision — Decode the row as the application stores it.
    fn decode_agent(&self, row: &Document) -> Result<Agent, SandboxStoreError> {
        P::read_agent(row)
    }

    // formal: no decision — Open the certified evidence of this Agent, if it has any.
    async fn read_source(
        &self,
        agent: &Agent,
        row: &Document,
        session: &mut ClientSession,
    ) -> Read<Option<EvidenceSource>> {
        let source = command_evidence::read_source(self.0, agent, row, session);
        source.await.map_err(failure)
    }

    // formal: no decision — Read the evidence of each command from the same source.
    async fn read_segmented(
        &self,
        source: &EvidenceSource,
        commands: &[(usize, AdmittedAgentCommand)],
        session: &mut ClientSession,
    ) -> Read<Vec<Read<CommandEvidence>>> {
        let commands = commands.iter().map(|(_, command)| command);
        let rows = command_evidence::read_for_audit(self.0, source, commands, session);
        let rows = rows.await.map_err(failure)?;
        Ok(rows.into_iter().map(|row| row.map_err(failure)).collect())
    }

    // formal: no decision — Scan the whole log. A damaged log is reported and never closed.
    async fn scan_legacy(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
        visit: impl FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send,
    ) -> Read<()> {
        let scan = complete_scan::complete(
            self.0,
            ScanCaller::Other,
            &agent.id,
            agent.conversation.last_seq,
            session,
            CompleteScanOptions {
                snapshot: false,
                failure_policy: IntegrityFailurePolicy::ReportOnly,
            },
            visit,
        );
        scan.await.map(drop).map_err(failure)
    }
}

// formal: core — Separate a driver failure and an unavailable store from damaged evidence. | MongoDB driver and Layer 2 store errors | No error text is kept. | task_audit::evidence_rules::audit_evidence_failure
fn failure(error: TransactionLogError) -> AuditReadError {
    let observed = match error {
        TransactionLogError::Driver(_) => StoredAuditFailure::Driver,
        TransactionLogError::Domain(SandboxStoreError::Unavailable(_)) => {
            StoredAuditFailure::Unavailable
        }
        TransactionLogError::Domain(_) => StoredAuditFailure::OtherDomain,
    };
    audit_evidence_failure(observed)
}
