//! Supply the existing Agent schema and certified/legacy snapshot readers.
use super::MongoSandboxStore;
use crate::store::{
    agent_log_integrity::{IntegrityFailurePolicy, TransactionLogError},
    agent_log_segments::command_evidence,
    agent_log_telemetry::ScanCaller,
};
use cma_core_store::task_audit::{evidence_rules::AuditReadError, AuditEvidencePort};
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, CommandEvidence},
    store::SandboxStoreError,
    Agent, AgentLogEntry,
};
use mongodb::{bson::Document, ClientSession};

pub(super) struct Port<'a>(pub(super) &'a MongoSandboxStore);

impl AuditEvidencePort for Port<'_> {
    type Source = command_evidence::EvidenceSource;

    fn decode_agent(&self, row: &Document) -> std::result::Result<Agent, SandboxStoreError> {
        crate::store::agents::read_agent(row)
    }

    async fn read_source(
        &self,
        agent: &Agent,
        row: &Document,
        session: &mut ClientSession,
    ) -> std::result::Result<Option<Self::Source>, AuditReadError> {
        command_evidence::read_source(self.0.logs(), agent, row, session)
            .await
            .map_err(observe_error)
    }

    async fn read_segmented(
        &self,
        source: &Self::Source,
        commands: &[(usize, AdmittedAgentCommand)],
        session: &mut ClientSession,
    ) -> std::result::Result<
        Vec<std::result::Result<CommandEvidence, AuditReadError>>,
        AuditReadError,
    > {
        command_evidence::read_for_audit(
            self.0.logs(),
            source,
            commands.iter().map(|(_, command)| command),
            session,
        )
        .await
        .map(|rows| {
            rows.into_iter()
                .map(|row| row.map_err(observe_error))
                .collect()
        })
        .map_err(observe_error)
    }

    async fn scan_legacy(
        &self,
        agent: &Agent,
        session: &mut ClientSession,
        visit: impl FnMut(AgentLogEntry) -> std::result::Result<(), SandboxStoreError> + Send,
    ) -> std::result::Result<(), AuditReadError> {
        crate::store::agent_log_integrity::scan_complete_log_with_policy(
            ScanCaller::Other,
            self.0,
            &agent.id,
            agent.conversation.last_seq,
            session,
            IntegrityFailurePolicy::ReportOnly,
            visit,
        )
        .await
        .map(|_| ())
        .map_err(observe_error)
    }
}

fn observe_error(error: TransactionLogError) -> AuditReadError {
    match error {
        TransactionLogError::Driver(_) => AuditReadError::Driver,
        TransactionLogError::Domain(SandboxStoreError::Unavailable(_)) => {
            AuditReadError::Unavailable
        }
        TransactionLogError::Domain(_) => AuditReadError::Invalid,
    }
}
