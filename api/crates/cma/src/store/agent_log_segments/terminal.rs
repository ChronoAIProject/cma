//! Lend the Trigger binding, the owner fence and the commands to the shared terminal evidence.
use crate::store::{
    agent_log_integrity::TransactionLogError,
    agent_ownership::FenceError,
    sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore},
    trigger_first_messages,
};
use cma_core_store::agent_log_segments::terminal::TerminalStore;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, CommandLedgerError, TriggerFirstMessageBinding},
    store::SandboxStoreError,
    Agent,
};
use layer2_core::AgentId;
use mongodb::{bson::Document, ClientSession, Collection};

pub(in crate::store) use cma_core_store::agent_log_segments::terminal::{
    project, reconcile, Receipt,
};

impl TerminalStore for MongoSandboxStore {
    fn agent_commands(&self) -> &Collection<Document> {
        &self.agent_commands
    }

    fn project_unsegmented<'a>(
        &'a self,
        command: &'a AdmittedAgentCommand,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(trigger_first_messages::project_terminal(
            self, command, session,
        ))
    }

    fn require_receipt<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<Option<TriggerFirstMessageBinding>, SandboxStoreError>> {
        Box::pin(trigger_first_messages::require_receipt(
            self, agent, session,
        ))
    }

    fn require_command_receipt<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), SandboxStoreError>> {
        Box::pin(trigger_first_messages::require_command_receipt_snapshot(
            self, agent, session,
        ))
    }

    fn fence_effect<'a>(
        &'a self,
        agent: &'a AgentId,
        session: &'a mut ClientSession,
    ) -> BoxFuture<'a, Result<(), TransactionLogError>> {
        Box::pin(async move {
            self.fence_agent_effect_transaction(agent, session)
                .await
                .map_err(|error| match error {
                    FenceError::Domain(error) => TransactionLogError::Domain(error),
                    FenceError::Driver(error) => TransactionLogError::Driver(error),
                })
        })
    }

    fn settle(
        proof: BoxFuture<'static, Result<bool, CommandLedgerError>>,
    ) -> BoxFuture<'static, Result<Result<bool, CommandLedgerError>, String>> {
        Box::pin(wait_for_reconciliation("segmented Trigger terminal", proof))
    }
}
