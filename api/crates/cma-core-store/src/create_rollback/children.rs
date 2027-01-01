//! Settle the exact Agent reservation alongside its failed Sandbox.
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

use super::{
    rules::{startup_publication, startup_write_authority, StartupPublication},
    CreateStartup,
};
use crate::guarded::{lifecycle_admission_filter, GuardedWriteError, TransitionOutcome};
use crate::sandbox_transactions::{retained_agents::rules::agent_write_applied, ApplyError};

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

// formal: blocked — Write the failed Agent, the parent event and any command result, in this order. | async write trait, MongoDB session and BSON | Decided by create_rollback::rules::startup_write_authority, create_rollback::rules::startup_publication and sandbox_transactions::retained_agents::rules::agent_write_applied. The failed Agent comes from CreateStartup::failed_child. | create_rollback::a_failed_child_writes_agent_event_and_command_in_order
pub async fn fail_agent(
    writes: &impl RollbackChildWrites,
    session: &mut ClientSession,
    parent: &Sandbox,
    startup: &CreateStartup,
    failure: &TypedFailure,
    command_failure: &CommandFailure,
    settled_operation_field: &str,
) -> Result<(), ApplyError> {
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
    let authority = startup_write_authority(
        &startup.lease.op_id,
        startup.lease.op_fence,
        agent.revision,
        current.revision,
    )
    .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    fields.insert(
        settled_operation_field,
        doc! {
            "operation_id": authority.operation_id, "op_fence": authority.fence,
            "observation_generation": authority.settled_revision,
        },
    );
    let filter = lifecycle_admission_filter(
        agent.id.as_str(),
        Some(startup.lease.op_fence),
        AgentStatus::Starting.as_str(),
        doc! {"revision": authority.current_revision, "op_lease": lease},
    )?;
    let command = startup.receipt.as_ref().map(|receipt| {
        (
            startup.lease.op_fence,
            receipt,
            startup.hold.as_deref(),
            command_failure,
        )
    });
    let publication = startup_publication(
        (current, &agent, &log, fields, filter),
        (&parent.id, &agent.id, at),
        command,
    );
    for step in publication.into_iter().flatten() {
        match step {
            StartupPublication::WriteAgent((current, next, log, fields, filter)) => {
                let written = writes
                    .write_failed_startup(session, current, next, log, fields, filter)
                    .await?;
                if !agent_write_applied(written) {
                    return Err(ApplyError::Domain(SandboxStoreError::Conflict));
                }
            }
            StartupPublication::AppendParentEvent((sandbox, agent, at)) => {
                writes
                    .append_event(
                        session,
                        sandbox,
                        at.clone(),
                        SandboxEventKind::AgentStatusChanged {
                            agent_id: agent.clone(),
                            from: AgentStatus::Starting,
                            to: AgentStatus::Failed,
                        },
                    )
                    .await?;
            }
            StartupPublication::SettleCommand((fence, receipt, hold, failure)) => {
                writes
                    .settle_failed_command(session, fence, receipt, hold, failure)
                    .await?;
            }
        }
    }
    Ok(())
}
