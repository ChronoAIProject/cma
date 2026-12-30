//! Original Open evidence for Worktree removal while the Sandbox is offline.

use super::*;

#[cfg(test)]
mod tests;

/// Read the original Open key from the caller's locked Workspace removal candidate.
pub(in crate::sandbox::store::memory) fn offline_worktree_materialization(
    state: &State,
    agent: &Agent,
    workspace: &Workspace,
    tree: &Worktree,
) -> Result<Option<String>, SandboxStoreError> {
    use SandboxStoreError::Conflict;
    let sandbox = state.domain.sandboxes.get(&agent.sandbox_id).ok_or(Conflict)?;
    let current = state.domain.workspaces.get(&workspace.id).ok_or(Conflict)?;
    if state.domain.agents.get(&agent.id) != Some(agent)
        || state.domain.worktrees.get(&tree.id) != Some(tree)
        || sandbox.id != agent.sandbox_id
        || sandbox.owner != agent.owner
        || sandbox.status != SandboxStatus::Paused
        || sandbox.runtime.is_some()
        || workspace.id != agent.workspace_id
        || workspace.sandbox_id != sandbox.id
        || workspace.owner != agent.owner
        || current.id != workspace.id
        || current.sandbox_id != workspace.sandbox_id
        || current.owner != workspace.owner
        || current.created_at != workspace.created_at
        || current.name != workspace.name
        || current.path != workspace.path
        || current.resolved_commit != workspace.resolved_commit
        || tree.id != agent.worktree_id
        || tree.agent_id.as_ref() != Some(&agent.id)
        || tree.workspace_id != workspace.id
        || tree.sandbox_id != sandbox.id
        || tree.owner != agent.owner
        || tree
            .name
            .strip_prefix("wt-")
            .and_then(|number| number.parse::<u64>().ok())
            .is_none_or(|number| number == 0)
        || tree.path != format!("{}/.worktrees/{}", workspace.path, tree.name)
    {
        return Err(Conflict);
    }
    let already_removed = tree.status == WorktreeStatus::Removed;
    let startup = state.agent_startup.get(&agent.id);
    if already_removed
        && agent.has_no_runtime_effects()
        && never_dispatched(agent)
        && tree.branch == format!("cma/{}", tree.name)
        && startup.is_none_or(|startup| {
            startup.open.is_none()
                && startup.publication.is_none()
                && empty_startup_journal(startup)
                && startup.lease.as_ref().is_none_or(unclaimed_startup)
        })
    {
        return Ok(None);
    }

    let startup = startup.ok_or(Conflict)?;
    let publication = startup.publication.as_ref();
    let lease = publication
        .map(|prior| &prior.lease)
        .or(startup.lease.as_ref());
    if lease.is_some_and(|lease| {
        lease.op_kind != MajorOpKind::StartAgent
            || lease.op_id.is_empty()
            || lease.originating_fence() == 0
            || lease.originating_fence() > lease.op_fence
    }) {
        return Err(Conflict);
    }

    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .and_then(|home| home.identity().ok())
        .ok_or(Conflict)?;
    let pinned_key = startup
        .open
        .as_ref()
        .map(|pin| {
            let key = pin
                .offline_worktree_key(
                    &home_identity,
                    workspace,
                    tree,
                    lease,
                    publication.map(|prior| &prior.proof),
                )
                .ok_or(Conflict)?;
            if agent
                .work
                .original_open
                .as_ref()
                .is_some_and(|receipt| !pin.matches_offline_receipt(agent, receipt))
            {
                return Err(Conflict);
            }
            Ok(key)
        })
        .transpose()?;

    if let Some(prior) = publication {
        if startup.lease.is_some()
            || prior.home_identity != home_identity
            || !matches!(
                tree.status,
                WorktreeStatus::Ready | WorktreeStatus::Removing | WorktreeStatus::Removed
            )
            || prior.ready_tree.base_commit.is_empty()
            || workspace.resolved_commit.as_ref() != Some(&tree.base_commit)
            || !published_worktree_matches(prior, agent, tree)
        {
            return Err(Conflict);
        }
        return Ok((!already_removed).then(|| prior.proof.effect_key.clone()));
    }

    // A pinned Open may have reached the receiver before its reply was lost.
    if let Some(key) = pinned_key {
        return Ok((!already_removed).then(|| key.to_owned()));
    }

    // All numbered startup dispatches pin Open before sending. The unclaimed
    // admission and the absence of runtime evidence qualify a reserved checkout.
    if tree.status == WorktreeStatus::Creating
        && tree.branch == format!("cma/{}", tree.name)
        && (tree.base_commit.is_empty()
            || workspace.resolved_commit.as_ref() == Some(&tree.base_commit))
        && empty_startup_journal(startup)
        && lease.is_some_and(unclaimed_startup)
        && never_dispatched(agent)
    {
        return Ok(None);
    }
    Err(Conflict)
}

fn published_worktree_matches(
    prior: &MemoryStartupPublication,
    agent: &Agent,
    tree: &Worktree,
) -> bool {
    let ready = &prior.ready_tree;
    let source = &prior.source_tree;
    let proof = &prior.proof;
    let Some(receipt) = crate::sandbox::agent_work::OriginalOpenReceipt::from_startup(
        prior.lease.op_id.clone(),
        prior.lease.originating_fence(),
        proof,
        prior.event.appended_at.clone(),
    ) else {
        return false;
    };
    let key = prior
        .lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    source.status == WorktreeStatus::Creating
        && source.branch == format!("cma/{}", source.name)
        && same_checkout(source, tree)
        && ready.status == WorktreeStatus::Ready
        && same_checkout(ready, tree)
        && ready.branch == tree.branch
        && proof.agent_id == agent.id
        && proof.authority_fence == prior.lease.op_fence
        && proof.effect_key == key.as_str()
        && proof.worktree_path == tree.path
        && proof.worktree_branch == tree.branch
        && tree.branch == format!("cma/{}-{key}", tree.name)
        && proof.worktree_base_commit == tree.base_commit
        && agent
            .work
            .original_open
            .as_ref()
            .is_none_or(|stored| stored == &receipt)
}

fn same_checkout(original: &Worktree, current: &Worktree) -> bool {
    original.id == current.id
        && original.agent_id == current.agent_id
        && original.workspace_id == current.workspace_id
        && original.sandbox_id == current.sandbox_id
        && original.owner == current.owner
        && original.name == current.name
        && original.path == current.path
        && original.base_commit == current.base_commit
}

fn unclaimed_startup(lease: &ActiveOpLease) -> bool {
    lease.op_kind == MajorOpKind::StartAgent
        && !lease.op_id.is_empty()
        && lease.owner_member == UNCLAIMED_STARTUP
        && lease.op_fence == 1
        && lease.originating_fence() == 1
        && lease.phase == OpExecPhase::Executing
}

fn empty_startup_journal(startup: &MemoryAgentStartup) -> bool {
    startup.receiver_epoch.is_none()
        && startup
            .first_command
            .as_ref()
            .is_none_or(|first| first.release_fence.is_none() && first.interruption.is_none())
}

fn never_dispatched(agent: &Agent) -> bool {
    agent.work.original_open.is_none()
        && agent.work.lease.is_none()
        && agent.work.receipts.is_empty()
        && agent.work.cleanup_debt.is_empty()
        && agent.work.cleanup_not_before.is_none()
        && agent.work.pre_restart_command_order.is_none()
        && agent.work.resolved_skills.is_none()
        && agent.work.warm_conversation_id.is_none()
        && agent.work.live_skills.is_empty()
        && agent.work.worktree_recoveries.is_empty()
        && agent.ready_at.is_none()
        && agent.conversation.conversation_id.is_none()
        && agent.conversation.runtime_generation.is_none()
        && agent.conversation.active_turn.is_none()
        && agent.conversation.operation.is_none()
        && agent.conversation.queued_messages.is_empty()
}
