//! Bind the shared legacy log proofs to the application's transactions, scans and accounting.
use super::*;
use crate::store::{
    agent_capacity_recovery::source, agent_log_segments::active_proof::Transaction,
    transaction_terminal::GuardedTerminal as _,
};
use cma_core_store::{
    agent_log_segments::active_proof::prepare_command::PrepareTransaction,
    agent_log_storage::{
        append_readback::CompleteLogReader, inactivity::audit::DormantLogStore,
        recovery::RecoveryLogRead, semantic_audit::SemanticAuditTerminal,
    },
    connection_recovery_activity,
};
use layer2_core::sandbox::SandboxAgentLogActivity;
use mongodb::{bson::RawDocumentBuf, ClientSession};
use proof::{LegacyProofStore, LogVisit};

impl SemanticAuditTerminal for MongoSandboxStore {
    // formal: no decision — Abort the original transaction with the existing terminal guard.
    fn abort<'a>(&'a self, session: &'a mut ClientSession) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let _ = session.abort_guarded().await;
        })
    }

    // formal: no decision — Forward the original aggregate to the existing fenced quarantine write.
    fn quarantine<'a>(
        &'a self,
        row: &'a Document,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(proof::quarantine_row(self, row))
    }
}

impl CompleteLogReader for MongoSandboxStore {
    // formal: no decision — Forward the complete scan that quarantines a damaged log.
    fn scan_complete<'a>(
        &'a self,
        caller: ScanCaller,
        agent_id: &'a AgentId,
        through: u64,
        session: &'a mut ClientSession,
        visit: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        Box::pin(scan_complete_log_with_snapshot_session(
            caller, self, agent_id, through, session, visit,
        ))
    }

    // formal: no decision — Forward the complete scan with the damage policy of the caller.
    fn scan_in_transaction<'a>(
        &'a self,
        caller: ScanCaller,
        agent_id: &'a AgentId,
        through: u64,
        session: &'a mut ClientSession,
        failure_policy: IntegrityFailurePolicy,
        visit: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        Box::pin(scan_complete_log_with_policy(
            caller,
            self,
            agent_id,
            through,
            session,
            failure_policy,
            visit,
        ))
    }
}

impl LegacyProofStore for MongoSandboxStore {
    type Caller = ScanCaller;

    // formal: no decision — Return the configured choice for this Agent.
    fn bounded_log_enabled(&self, agent_id: &AgentId) -> bool {
        MongoSandboxStore::bounded_log_enabled(self, agent_id)
    }

    // formal: no decision — Supply the application's head digest.
    fn hash_head(&self) -> fn(&[u8]) -> [u8; HASH_BYTES] {
        hash_raw
    }

    // Reconciliation retains a command-specific disposition in its transaction. It
    // reports proof failures without quarantining the Agent.
    // formal: no decision — Name the only caller that records its own disposition.
    fn disposition_caller() -> ScanCaller {
        ScanCaller::CommandReconciliation
    }

    // formal: no decision — Account the structural audit and ignore its result.
    fn audit_corruption<'a>(
        &'a self,
        agent: &'a Agent,
        caller: ScanCaller,
        session: &'a mut ClientSession,
        snapshot: bool,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let _ = scan::scan_corruption(
                caller,
                &self.agent_log,
                &agent.id,
                agent.conversation.last_seq,
                session,
                ScanOptions::new(snapshot, self.scan_cooperation),
            )
            .await;
        })
    }

    // formal: no decision — Scan the complete log on the caller's session.
    fn scan_log<'a>(
        &'a self,
        caller: ScanCaller,
        agent_id: &'a AgentId,
        through: u64,
        session: &'a mut ClientSession,
        snapshot: bool,
        visit: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>> {
        Box::pin(scan_collection(
            caller,
            &self.agent_log,
            agent_id,
            through,
            session,
            ScanOptions::new(snapshot, self.scan_cooperation),
            visit,
        ))
    }
}

impl RecoveryLogRead for MongoSandboxStore {
    // formal: no decision — Forward the selected filter, projection and caller session to the measured point read.
    fn recovery_log_point<'a>(
        &'a self,
        filter: Document,
        id_only: bool,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<RawDocumentBuf>, TransactionLogError>> {
        Box::pin(proof::point_read(self, filter, id_only, session, false))
    }
}

impl DormantLogStore for MongoSandboxStore {
    // formal: no decision — Supply the application's guard of one fenced transaction.
    fn transaction(&self) -> &dyn PrepareTransaction {
        &Transaction
    }

    // formal: no decision — Supply the existing recovery fence of this Agent row.
    fn envelope_filter(agent: &Agent, row: &Document) -> Result<Document, SandboxStoreError> {
        source::envelope_filter(agent, row)
    }

    // formal: no decision — Supply the application's activity clock.
    fn activity(row: &Document, agent: &Agent, head: &AgentLogEntry) -> SandboxAgentLogActivity {
        connection_recovery_activity::project_head(
            head,
            connection_recovery_activity::activity_time(row, agent, head),
        )
    }
}
