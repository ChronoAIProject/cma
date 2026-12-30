//! Settle the exact Agent reservation alongside its failed Sandbox.
use cma_kit_mongo::guarded::{lifecycle_admission_filter, GuardedWriteError, TransitionOutcome};
use layer2_core::sandbox::agent_io::{AdmissionReceipt, CommandFailure};
use layer2_core::sandbox::{
    Agent, AgentLogEntry, AgentLogKind, AgentStatus, Sandbox, SandboxEventKind, SandboxStoreError,
    TypedFailure,
};
use layer2_core::SandboxId;
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use super::CreateStartup;
use crate::sandbox_transactions::ApplyError;

/// Application-owned codecs and write adapters used by the original transaction.
#[async_trait::async_trait]
pub trait RollbackChildWrites: Sync {
    fn replacement_fields(&self, agent: &Agent) -> Result<Document, SandboxStoreError>;

    async fn write_failed_startup(
        &self,
        session: &mut ClientSession,
        current: &Agent,
        next: &Agent,
        log: &AgentLogEntry,
        fields: Document,
        filter: Document,
    ) -> Result<TransitionOutcome, GuardedWriteError>;

    async fn append_event(
        &self,
        session: &mut ClientSession,
        sandbox_id: &SandboxId,
        at: String,
        kind: SandboxEventKind,
    ) -> Result<(), ApplyError>;

    async fn settle_failed_command(
        &self,
        session: &mut ClientSession,
        fence: u64,
        receipt: &AdmissionReceipt,
        hold: Option<&str>,
        failure: &CommandFailure,
    ) -> Result<(), ApplyError>;
}

fn guarded(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(message))
        }
    }
}

// formal: open — Fail the exact startup child and preserve the guarded update, Sandbox event and optional command settlement order. | create_rollback::failed_child_retains_startup_lineage
pub async fn fail_agent(
    writes: &impl RollbackChildWrites,
    session: &mut ClientSession,
    parent: &Sandbox,
    startup: &CreateStartup,
    failure: &TypedFailure,
    command_failure: &CommandFailure,
    settled_operation_field: &str,
) -> Result<(), ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let current = &startup.agent;
    let at = &command_failure.at;
    let agent = startup
        .failed_child(parent, failure, at)
        .map_err(ApplyError::Domain)?;
    let lease = mongodb::bson::serialize_to_document(&startup.lease)
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    let log = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: at.clone(),
        kind: AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        },
    };
    let mut fields = writes
        .replacement_fields(&agent)
        .map_err(ApplyError::Domain)?;
    let number = |v| i64::try_from(v).map_err(|_| conflict());
    fields.insert(
        settled_operation_field,
        doc! {
            "operation_id": &startup.lease.op_id, "op_fence": number(startup.lease.op_fence)?,
            "observation_generation": number(agent.revision)?,
        },
    );
    let filter = lifecycle_admission_filter(
        agent.id.as_str(),
        Some(startup.lease.op_fence),
        "starting",
        doc! {"revision": number(current.revision)?, "op_lease": lease},
    )
    .map_err(guarded)?;
    let result = writes
        .write_failed_startup(session, current, &agent, &log, fields, filter)
        .await
        .map_err(guarded)?;
    if result != TransitionOutcome::Applied {
        return Err(conflict());
    }
    writes
        .append_event(
            session,
            &parent.id,
            at.clone(),
            SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id,
                from: AgentStatus::Starting,
                to: AgentStatus::Failed,
            },
        )
        .await?;
    if let Some(receipt) = startup.receipt.as_ref() {
        writes
            .settle_failed_command(
                session,
                startup.lease.op_fence,
                receipt,
                startup.hold.as_deref(),
                command_failure,
            )
            .await?;
    }
    Ok(())
}
