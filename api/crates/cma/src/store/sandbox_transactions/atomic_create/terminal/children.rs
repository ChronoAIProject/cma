//! Bind the existing Agent and command writers to the caller's MongoDB session.
use super::{ApplyError, MongoSandboxStore};
use cma_core_store::agent_worker_transaction::startup_write::{append_startup, StartupAppend};
use cma_core_store::create_rollback::{children, CreateStartup};
use layer2_core::sandbox::agent_io::{AdmissionReceipt, CommandFailure};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, Sandbox, SandboxEventKind, SandboxStoreError, TypedFailure,
};
use layer2_core::SandboxId;
use mongodb::{bson::Document, ClientSession};

use cma_core_store::guarded::{lifecycle_admission_filter, GuardedWriteError, TransitionOutcome};
use mongodb::bson::doc;

fn guarded(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(message))
        }
    }
}

#[async_trait::async_trait]
impl children::RollbackChildWrites for MongoSandboxStore {
    fn replacement_fields(&self, agent: &Agent) -> Result<Document, SandboxStoreError> {
        crate::store::agents::agent_replacement_fields(agent)
    }

    fn startup_filter(
        &self,
        agent_id: &str,
        fence: u64,
        revision: i64,
        lease: Document,
    ) -> Result<Document, ApplyError> {
        lifecycle_admission_filter(
            agent_id,
            Some(fence),
            "starting",
            doc! {"revision": revision, "op_lease": lease},
        )
        .map_err(guarded)
    }

    async fn write_failed_startup(
        &self,
        session: &mut ClientSession,
        current: &Agent,
        next: &Agent,
        log: &AgentLogEntry,
        fields: Document,
        filter: Document,
    ) -> Result<(), ApplyError> {
        let append = StartupAppend {
            current,
            next,
            logs: std::slice::from_ref(log),
            fields,
            filter,
        };
        let result = append_startup((self.logs(), self.core()), append, session)
            .await
            .map_err(guarded)?;
        if result != TransitionOutcome::Applied {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        Ok(())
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
