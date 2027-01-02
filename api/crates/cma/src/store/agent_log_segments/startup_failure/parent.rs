//! A failed cold Create cannot leave an unclaimable lifecycle Agent behind.
use super::*;
use crate::store::agent_control_transaction::undispatched::no_open_record;
use crate::store::agent_log_segments::{
    admission::first_message::command_witness,
    publication::{self, PublicationIdentity},
};
use crate::store::agents::STARTUP_UNCLAIMED;
use crate::store::sandbox_transactions::ApplyError as CreateError;
use crate::store::worktrees::read_worktree;
use cma_am_mongo_primitives::guarded::lifecycle_admission_filter;
use layer2_core::sandbox::{
    AgentOrigin, Sandbox, SandboxOrigin, SandboxStatus, TypedFailure, Workspace, Worktree,
    WorktreeStatus,
};

pub(crate) fn bootstrap_failure(
    parent: &Sandbox,
    workspace: &Workspace,
    agent: &Agent,
    tree: &Worktree,
    at: &str,
) -> Result<FailedProjection, SandboxStoreError> {
    let SandboxOrigin::Lifecycle { operation_id } = &parent.origin else {
        return Err(SandboxStoreError::Conflict);
    };
    if parent.status != SandboxStatus::Failed
        || !matches!(&agent.origin, AgentOrigin::Lifecycle {operation_id: id} if id == operation_id)
        || agent.owner != parent.owner
        || agent.sandbox_id != parent.id
        || agent.workspace_id != workspace.id
        || agent.status != AgentStatus::Starting
        || agent.requested_stop_reason.is_some()
        || agent.work.lease.is_some()
        || !agent.has_no_runtime_effects()
        || !agent.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StartAgent
                && lease.op_id == *operation_id
                && lease.phase == OpExecPhase::Executing
                && lease.owner_member == STARTUP_UNCLAIMED
                && lease.op_fence == 1
        })
        || tree.id != agent.worktree_id
        || tree.status != WorktreeStatus::Creating
        || tree.agent_id.as_ref() != Some(&agent.id)
        || tree.owner != agent.owner
        || tree.sandbox_id != agent.sandbox_id
        || tree.workspace_id != agent.workspace_id
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut tree = tree.clone();
    tree.transition(WorktreeStatus::Failed)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let failure = match &parent.failure {
        Some(reason) if reason.class == "sandbox_create_access_timeout" => TypedFailure {
            class: reason.class.clone(),
            detail: layer2_core::sandbox::SandboxLifecycleResult::CREATE_ACCESS_TIMEOUT.into(),
        },
        _ => TypedFailure {
            class: "agent_parent_failed".into(),
            detail: "The Sandbox could not start".into(),
        },
    };
    let mut next = agent.clone();
    if let Some(first) = &mut next.conversation.first_message {
        first
            .fail_startup(at.into())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    }
    FailedProjection::from_reason(next, tree, failure, at).map_err(ApplyError::into_store)
}

pub(in crate::store) async fn fail_bootstrap(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    parent: &Sandbox,
    workspace: Option<&Workspace>,
    operation_id: &str,
    at: &str,
) -> Result<(), CreateError> {
    // A lifecycle can reserve its Agent before the parent's Agent ID is visible.
    // Match the same unique admission key, even when the Workspace row is absent.
    let conflict = || CreateError::Domain(SandboxStoreError::Conflict);
    let origin = AgentOrigin::Lifecycle {
        operation_id: operation_id.to_owned(),
    };
    let digest = layer2_core::profiles::content_digest(&origin).map_err(|_| conflict())?;
    let filter = doc! {
        "owner": parent.owner.as_str(), "creation_key": format!("lifecycle:{digest}"),
    };
    let Some(row) = scope
        .find_one(&store.agents, filter)
        .await
        .map_err(CreateError::Driver)?
    else {
        return Ok(());
    };
    let workspace = workspace.ok_or_else(conflict)?;
    let current = read_agent(&row).map_err(CreateError::Domain)?;
    if current.sandbox_id != parent.id
        || current.workspace_id != workspace.id
        || current.owner != parent.owner
        || current.origin != origin
    {
        return Err(conflict());
    }
    publish(store, scope, parent, workspace, &row, &current, at)
        .await
        .map_err(|error| match error {
            ApplyError::Driver(error) => CreateError::Driver(error),
            error => CreateError::Domain(error.into_store()),
        })
}

async fn publish(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    parent: &Sandbox,
    workspace: &Workspace,
    row: &Document,
    current: &Agent,
    at: &str,
) -> Result<(), ApplyError> {
    if !no_open_record(row, current)
        || current.requested_stop_reason.is_some()
        || current.work.lease.is_some()
        || ["startup_receiver_epoch", "runtime_attachment"]
            .iter()
            .any(|key| row.get(*key).is_some_and(|value| *value != Bson::Null))
    {
        return Err(SandboxStoreError::Conflict.into());
    }
    if current.status != AgentStatus::Starting {
        let settled = matches!(
            current.status,
            AgentStatus::Stopped | AgentStatus::Deleted | AgentStatus::Failed
        ) && current.operation_lease().is_none()
            && current
                .conversation
                .first_message
                .as_ref()
                .is_none_or(|first| first.is_terminal());
        return if settled {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict.into())
        };
    }
    let lease = current
        .operation_lease()
        .ok_or(SandboxStoreError::Conflict)?;
    let tree = scope
        .find_one(
            &store.worktrees,
            doc! {"_id": current.worktree_id.as_str(), "op_lease": {"$exists": false}},
        )
        .await?
        .as_ref()
        .map(read_worktree)
        .transpose()?
        .ok_or(SandboxStoreError::Conflict)?;
    if !tree.base_commit.is_empty() {
        return Err(SandboxStoreError::Conflict.into());
    }
    let failed = bootstrap_failure(parent, workspace, current, &tree, at)?;
    let command = command_witness(store, row, current, scope.session()).await?;
    if command.receipt.is_some() != command.pending
        || command.pending != current.conversation.first_message.is_some()
    {
        return Err(SandboxStoreError::Conflict.into());
    }
    let filter = lifecycle_admission_filter(
        current.id.as_str(),
        Some(lease.op_fence),
        "starting",
        doc! {
            "revision": signed(current.revision, "Agent revision").map_err(invalid)?,
            "op_lease": row.get_document("op_lease").map_err(invalid)?,
            "startup_open_payload": {"$exists": false},
            "startup_open_provenance": {"$exists": false},
        },
    )?;
    let operation = PublicationIdentity {
        key: lease
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("fail_parent_create")
            .to_string(),
        fingerprint: publication::request_digest(&(
            parent.revision,
            lease,
            &command.receipt,
            &failed.agent,
        ))?,
        appended_at: at.into(),
    };
    failed
        .publish_guarded(store, scope, row, current, operation, filter)
        .await?;
    failed.publish_worktree(store, scope, &tree).await?;
    failed.append_event(store, scope).await?;
    if let Some(receipt) = command.receipt.as_ref() {
        store
            .settle_startup_failure(
                scope.session(),
                lease.op_fence,
                receipt,
                command.hold.as_deref(),
                &failed.command_failure,
            )
            .await
            .map_err(ApplyError::command)?;
    }
    let settled = transition_with_fence_where(
        &store.agents, scope.session(), current.id.as_str(), lease.op_fence, "failed",
        doc! {
            "revision": signed(failed.agent.revision, "Agent revision").map_err(invalid)?,
            "op_lease": row.get_document("op_lease").map_err(invalid)?,
        },
        doc! {"$set": {(SETTLED_OPERATION): {
            "operation_id": &lease.op_id, "op_fence": signed(lease.op_fence, "Agent fence").map_err(invalid)?,
            "observation_generation": signed(failed.agent.revision, "Agent revision").map_err(invalid)?,
        }}},
    ).await?;
    if settled != TransitionOutcome::Applied {
        return Err(SandboxStoreError::Conflict.into());
    }
    Ok(())
}
