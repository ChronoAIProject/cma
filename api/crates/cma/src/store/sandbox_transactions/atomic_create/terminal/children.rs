//! Settle the exact Agent reservation alongside its failed Sandbox.
use super::*;

fn guarded(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(message))
        }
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
    let mut fields =
        crate::store::agents::agent_replacement_fields(&agent).map_err(ApplyError::Domain)?;
    let number = |v| i64::try_from(v).map_err(|_| conflict());
    fields.insert(
        crate::store::agent_failure_pacing::ownership::SETTLED_OPERATION,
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
    let result = crate::store::agent_worker_transaction::segmented::write_startup_legacy(
        store,
        session,
        current,
        &agent,
        &[log],
        fields,
        filter,
    )
    .await
    .map_err(guarded)?;
    if result != TransitionOutcome::Applied {
        return Err(conflict());
    }
    crate::store::sandbox_events::append_in_transaction(
        store,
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
        store
            .settle_startup_failure(
                session,
                startup.lease.op_fence,
                receipt,
                startup.hold.as_deref(),
                command_failure,
            )
            .await
            .map_err(|error| match error {
                crate::store::agent_commands::ApplyError::Driver(error) => {
                    ApplyError::Driver(error)
                }
                crate::store::agent_commands::ApplyError::Domain(_) => conflict(),
            })?;
    }
    Ok(())
}
