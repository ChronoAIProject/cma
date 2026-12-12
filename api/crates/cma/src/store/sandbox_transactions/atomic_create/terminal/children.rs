//! Settle the exact Agent reservation alongside its failed Sandbox.
use super::*;

pub(super) async fn fail_cold_reservation(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    persisted: &Document,
    parent: &Sandbox,
    failure: &TypedFailure,
    command_failure: &CommandFailure,
) -> Result<(), ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let workspace = store
        .fail_cold_workspace(session, persisted, parent, failure, &command_failure.at)
        .await?;
    // Cold admission reserves the Agent before the supervisor is ready. Read
    // it with the parent write locked: the lifecycle's Agent ID can still lag.
    let SandboxOrigin::Lifecycle { operation_id } = &parent.origin else {
        return Err(conflict());
    };
    let origin = AgentOrigin::Lifecycle {
        operation_id: operation_id.clone(),
    };
    let digest = layer2_core::profiles::content_digest(&origin).map_err(|_| conflict())?;
    let Some(row) = store
        .agents
        .find_one(doc! {
            "owner": parent.owner.as_str(), "creation_key": format!("lifecycle:{digest}"),
        })
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?
    else {
        return Ok(());
    };
    let agent = crate::store::agents::read_agent(&row).map_err(ApplyError::Domain)?;
    if agent.sandbox_id != parent.id
        || agent.origin != origin
        || Some(&agent.workspace_id) != workspace.as_ref()
        || !crate::store::agent_control_transaction::undispatched::no_open_record(&row, &agent)
        || agent.requested_stop_reason.is_some()
        || agent.work.lease.is_some()
    {
        return Err(conflict());
    }
    // A completed owner operation may have consumed the reservation already.
    // Neither a live successor nor a control still in flight is absence.
    if agent.status != AgentStatus::Starting {
        let settled = matches!(
            agent.status,
            AgentStatus::Stopped | AgentStatus::Deleted | AgentStatus::Failed
        ) && agent.operation_lease().is_none()
            && agent
                .conversation
                .first_message
                .as_ref()
                .is_none_or(|first| first.is_terminal());
        return if settled { Ok(()) } else { Err(conflict()) };
    }
    let lease = agent.operation_lease().ok_or_else(conflict)?.clone();
    let witness = crate::store::agent_log_segments::admission::first_message::command_witness(
        store, &row, &agent, session,
    )
    .await
    .map_err(guarded)?;
    if witness.pending != witness.receipt.is_some()
        || witness.pending != agent.conversation.first_message.is_some()
    {
        return Err(conflict());
    }
    let tree_row = startup_row(&store.worktrees, agent.worktree_id.as_str(), session).await?;
    let mut tree = crate::store::worktrees::read_worktree(&tree_row).map_err(ApplyError::Domain)?;
    if tree.agent_id.as_ref() != Some(&agent.id)
        || tree.owner != parent.owner
        || tree.workspace_id != agent.workspace_id
        || tree.sandbox_id != parent.id
        || !tree.base_commit.is_empty()
        || tree.status != WorktreeStatus::Creating
    {
        return Err(conflict());
    }
    tree.transition(WorktreeStatus::Failed)
        .map_err(|_| conflict())?;
    let revision = tree_row.get_i64("revision").map_err(|_| conflict())?;
    let fields =
        crate::store::worktrees::worktree_replacement_fields(&tree).map_err(ApplyError::Domain)?;
    let changed = store
        .worktrees
        .update_one(
            doc! {"_id": tree.id.as_str(), "status": "creating", "revision": revision,
            "op_lease": {"$exists": false}},
            doc! {"$set": fields},
        )
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if changed.matched_count != 1 {
        return Err(conflict());
    }
    let startup = CreateStartup {
        agent,
        lease,
        receipt: witness.receipt,
        hold: witness.hold,
    };
    fail_agent(store, session, parent, &startup, failure, command_failure).await
}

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
    let corrupt = |e: layer2_core::sandbox::SandboxModelError| {
        ApplyError::Domain(SandboxStoreError::Corrupt(e.to_string()))
    };
    let lease = startup.agent_guard(parent)?;
    let current = &startup.agent;
    let mut agent = current.clone();
    let at = &command_failure.at;
    if let Some(first) = &mut agent.conversation.first_message {
        first.fail_startup(at.clone()).map_err(corrupt)?;
    }
    agent.work.settle(at.clone());
    agent.fail(failure.clone(), at.clone()).map_err(corrupt)?;
    agent.conversation.last_seq = agent
        .conversation
        .last_seq
        .checked_add(1)
        .ok_or_else(conflict)?;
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
