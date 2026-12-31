//! The retained Agents of this store and the steps of the owner of their logs.

use crate::store::agent_log_integrity::{
    audit_checkpoint, prepare_append, scan_complete_log_with_session, LogSummary,
    SemanticCheckpoint, TransactionLogError,
};
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::agent_log_segments::writer_commit::{
    publish_existing, AggregateUpdate, PublicationInput,
};
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agents::read_agent;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_transactions::ApplyError;
use cma_core_store::retained_revive_agents;
#[cfg(test)]
pub(super) use cma_core_store::sandbox_transactions::retained_agents::paused_agent_successor;
use cma_core_store::sandbox_transactions::retained_agents::{
    AgentChange, LogAppend, RetainedAgentCalls,
};
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::SandboxLifecycleAgentMutation;
use layer2_core::sandbox::{Agent, Sandbox};
use mongodb::bson::Document;
use mongodb::ClientSession;

use super::RetainedAgentPublication;

#[cfg(test)]
#[path = "agents/attachment_tests.rs"]
pub(super) mod retained_attachment;
#[cfg(test)]
#[path = "agents/settlement_tests.rs"]
mod settlement;

pub(super) type AuditedLog = (LogSummary, SemanticCheckpoint);

fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Domain(error) => ApplyError::Domain(error),
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
    }
}

pub(super) fn agent_calls() -> RetainedAgentCalls<MongoSandboxStore, AuditedLog> {
    RetainedAgentCalls {
        read_agent,
        publish: |store, scope, agent| {
            Box::pin(async move {
                publish_existing(
                    store,
                    scope,
                    PublicationInput {
                        operation: &agent.operation,
                        current: agent.current,
                        next: agent.next,
                        logs: &agent.logs,
                        capacity: agent.capacity,
                        result_digest: agent.result_digest,
                    },
                    AggregateUpdate {
                        filter: agent.filter,
                        fields: agent.fields,
                    },
                )
                .await
                .map_err(log_error)?;
                Ok(())
            })
        },
        read_log: |store, session, agent| {
            Box::pin(async move {
                let mut entries = Vec::new();
                let summary = scan_complete_log_with_session(
                    ScanCaller::CommandAdmission,
                    store,
                    &agent.id,
                    agent.conversation.last_seq,
                    session,
                    |entry| {
                        entries.push(entry);
                        Ok(())
                    },
                )
                .await
                .map_err(log_error)?;
                let checkpoint = audit_checkpoint(store, agent, &entries, session)
                    .await
                    .map_err(log_error)?;
                Ok((summary, checkpoint))
            })
        },
        append: |(current, next), logs, capacity, (summary, checkpoint)| {
            let semantic = checkpoint.after_append(logs, next)?;
            let prepared =
                prepare_append(current, &summary, logs, next.revision, semantic, capacity)?;
            Ok(LogAppend {
                integrity: prepared.integrity,
                documents: prepared.documents,
            })
        },
    }
}

impl MongoSandboxStore {
    pub(in crate::store) async fn retained_agents_in_scope(
        &self,
        scope: &mut TransactionScope<'_>,
        filter: Document,
    ) -> Result<Vec<Document>, ApplyError> {
        retained_revive_agents::retained_agents(scope, &self.agents, filter).await
    }

    pub(in crate::store) async fn try_retained_agents_in_scope(
        &self,
        scope: &mut TransactionScope<'_>,
        filter: Document,
    ) -> Result<Option<Vec<Document>>, ApplyError> {
        retained_revive_agents::try_retained_agents(scope, &self.agents, filter).await
    }

    pub(super) async fn verify_pause_profile_roster(
        &self,
        scope: &mut TransactionScope<'_>,
        expected: &Sandbox,
    ) -> Result<(), ApplyError> {
        retained_revive_agents::verify_pause_profile_roster(
            scope,
            &self.workspaces,
            &self.agents,
            &expected.id,
            &expected.owner,
            crate::store::workspaces::read_workspace,
            read_agent,
        )
        .await
    }

    pub(in crate::store) async fn publish_retained_agent_in_scope(
        &self,
        scope: &mut TransactionScope<'_>,
        lease: &ActiveOpLease,
        current: &Agent,
        change: &SandboxLifecycleAgentMutation,
        at: &str,
        publication: RetainedAgentPublication<'_>,
    ) -> Result<(), ApplyError> {
        let agent = AgentChange {
            current,
            change,
            at,
        };
        self.core()
            .publish_retained_agent(self, scope, lease, agent, publication, &agent_calls())
            .await
    }

    pub(in crate::store) async fn publish_legacy_retained_agent(
        &self,
        session: &mut ClientSession,
        row: &Document,
        current: &Agent,
        change: &SandboxLifecycleAgentMutation,
        at: &str,
        publication: RetainedAgentPublication<'_>,
    ) -> Result<(), ApplyError> {
        let agent = AgentChange {
            current,
            change,
            at,
        };
        self.core()
            .publish_unsegmented_agent(self, session, row, agent, publication, &agent_calls())
            .await
    }

    pub(super) async fn fence_paused_agent(
        &self,
        session: &mut ClientSession,
        row: &Document,
        previous: &Agent,
        change: &SandboxLifecycleAgentMutation,
        pause: &ActiveOpLease,
        at: &str,
    ) -> Result<u64, ApplyError> {
        let agent = AgentChange {
            current: previous,
            change,
            at,
        };
        self.core()
            .fence_retained_agent(self, session, row, agent, pause, &agent_calls())
            .await
    }

    pub(super) async fn fence_retained_agents_without_a_lease(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        revive: &ActiveOpLease,
    ) -> Result<(), ApplyError> {
        self.core()
            .fence_leaseless_agents(session, sandbox, revive)
            .await
    }
}
