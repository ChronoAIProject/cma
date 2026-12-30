//! Bind the existing Agent and command writers to the caller's MongoDB session.
use super::{ApplyError, MongoSandboxStore};
use cma_core_store::create_rollback::{children, CreateStartup};
use layer2_core::sandbox::agent_io::{AdmissionReceipt, CommandFailure};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, Sandbox, SandboxEventKind, SandboxStoreError, TypedFailure,
};
use layer2_core::SandboxId;
use mongodb::{bson::Document, ClientSession};

use cma_am_mongo_primitives::guarded::{GuardedWriteError, TransitionOutcome};

#[async_trait::async_trait]
impl children::RollbackChildWrites for MongoSandboxStore {
    fn replacement_fields(&self, agent: &Agent) -> Result<Document, SandboxStoreError> {
        crate::store::agents::agent_replacement_fields(agent)
    }

    async fn write_failed_startup(
        &self,
        session: &mut ClientSession,
        current: &Agent,
        next: &Agent,
        log: &AgentLogEntry,
        fields: Document,
        filter: Document,
    ) -> Result<TransitionOutcome, GuardedWriteError> {
        crate::store::agent_worker_transaction::segmented::write_startup_legacy(
            self,
            session,
            current,
            next,
            std::slice::from_ref(log),
            fields,
            filter,
        )
        .await
    }

    async fn append_event(
        &self,
        session: &mut ClientSession,
        sandbox_id: &SandboxId,
        at: String,
        kind: SandboxEventKind,
    ) -> Result<(), ApplyError> {
        crate::store::sandbox_events::append_in_transaction(self, session, sandbox_id, at, kind)
            .await?;
        Ok(())
    }

    async fn settle_failed_command(
        &self,
        session: &mut ClientSession,
        fence: u64,
        receipt: &AdmissionReceipt,
        hold: Option<&str>,
        failure: &CommandFailure,
    ) -> Result<(), ApplyError> {
        self.settle_startup_failure(session, fence, receipt, hold, failure)
            .await
            .map_err(|error| match error {
                crate::store::agent_commands::ApplyError::Driver(error) => {
                    ApplyError::Driver(error)
                }
                crate::store::agent_commands::ApplyError::Domain(_) => {
                    ApplyError::Domain(SandboxStoreError::Conflict)
                }
            })
    }
}

pub(super) async fn fail_agent(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    parent: &Sandbox,
    startup: &CreateStartup,
    failure: &TypedFailure,
    command_failure: &CommandFailure,
) -> Result<(), ApplyError> {
    children::fail_agent(
        store,
        session,
        parent,
        startup,
        failure,
        command_failure,
        crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION,
    )
    .await
}
