//! Original Open evidence for Worktree removal while the Sandbox is offline.

use super::open::{observed_lease, observed_proof, observed_tree, observed_workspace};
use super::*;
use cma_operation_runner::fenced_timeout::remove_workspace_offline::{
    removal_directory_worktree, removal_home_identity, removal_worktree_ordinal,
};
use cma_operation_runner::fenced_timeout::remove_workspace_store::memory_removal_locked_parent;
use cma_operation_runner::original_open::{
    OfflineAgent, OfflineDispatch, OfflineOpenRoute, OfflineParent, OfflineStartup,
    OfflineStartupJournal, OpenKey, PublishedCheckout, compare_published_open_receipt,
    offline_no_dispatch, offline_open_pristine, offline_open_reserved, offline_open_route,
    offline_open_scope, offline_published_checkout, offline_published_entry, offline_startup_lease,
    offline_startup_unclaimed,
};

#[cfg(test)]
mod tests;

/// Read the original Open key from the caller's locked Workspace removal candidate.
// formal: open — Qualify the locked scope, pristine removed checkout, original lease, pin, published checkout or reserved route. | cma_operation_runner::original_open::{offline_open_scope, offline_open_pristine, offline_startup_lease, offline_open_route, offline_open_reserved}
pub(in crate::sandbox::store::memory) fn offline_worktree_materialization(
    state: &State,
    agent: &Agent,
    workspace: &Workspace,
    tree: &Worktree,
) -> Result<Option<String>, SandboxStoreError> {
    use SandboxStoreError::Conflict;
    let sandbox = state.sandboxes.get(&agent.sandbox_id).ok_or(Conflict)?;
    let current = state.workspaces.get(&workspace.id).ok_or(Conflict)?;
    let ordinal = removal_worktree_ordinal(&tree.name);
    let path = removal_directory_worktree(&workspace.path, &tree.name, ordinal, &tree.path);
    if !offline_open_scope(
        OfflineParent {
            id: sandbox.id.as_str(),
            owner: sandbox.owner.as_str(),
            status: sandbox.status,
            runtime: sandbox.runtime.is_some(),
        },
        observed_workspace(current),
        observed_workspace(workspace),
        OfflineAgent {
            id: agent.id.as_str(),
            workspace: agent.workspace_id.as_str(),
            sandbox: agent.sandbox_id.as_str(),
            owner: agent.owner.as_str(),
            tree: agent.worktree_id.as_str(),
        },
        observed_tree(tree),
        memory_removal_locked_parent(state.agents.get(&agent.id), agent, |locked, captured| {
            locked == captured
        }),
        memory_removal_locked_parent(state.worktrees.get(&tree.id), tree, |locked, captured| {
            locked == captured
        }),
        path,
    ) {
        return Err(Conflict);
    }
    let startup = state.agent_startup.get(&agent.id);
    let unmaterialized_branch = format!("cma/{}", tree.name);
    let journal = |startup: &MemoryAgentStartup| OfflineStartupJournal {
        receiver: startup.receiver_epoch.is_some(),
        first_release: startup
            .first_command
            .as_ref()
            .is_some_and(|first| first.release_fence.is_some()),
        first_interruption: startup
            .first_command
            .as_ref()
            .is_some_and(|first| first.interruption.is_some()),
    };
    if offline_open_pristine(
        tree.status,
        agent.has_no_runtime_effects(),
        never_dispatched(agent),
        &tree.branch,
        &unmaterialized_branch,
        startup.map(|startup| OfflineStartup {
            pin: startup.open.is_some(),
            publication: startup.publication.is_some(),
            journal: journal(startup),
            lease_unclaimed: startup.lease.as_ref().map(unclaimed_startup),
        }),
    ) {
        return Ok(None);
    }

    let startup = startup.ok_or(Conflict)?;
    let publication = startup.publication.as_ref();
    let lease = offline_startup_lease(
        publication.map(|prior| observed_lease(&prior.lease)),
        startup.lease.as_ref().map(observed_lease),
    )
    .map_err(|()| Conflict)?;

    let home_identity = removal_home_identity(
        sandbox
            .lifecycle
            .home
            .as_ref()
            .and_then(|home| home.attachment())
            .map(|home| home.identity()),
    )
    .map_err(|_| Conflict)?;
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
                .ok_or(())?;
            pin.check_offline_receipt(agent, agent.work.original_open.as_ref())?;
            Ok(key)
        })
        .transpose();

    match offline_open_route(pinned_key, publication.is_some(), tree.status) {
        OfflineOpenRoute::Conflict => return Err(Conflict),
        OfflineOpenRoute::Pinned(key) => return Ok(key.map(str::to_owned)),
        OfflineOpenRoute::ReadPublication => {
            let prior = publication.ok_or(Conflict)?;
            if !offline_published_entry(
                startup.lease.is_some(),
                &prior.home_identity,
                &home_identity,
                observed_workspace(workspace),
                observed_tree(tree),
                observed_tree(&prior.ready_tree),
            ) {
                return Err(Conflict);
            }
            return published_worktree_key(prior, agent, tree)
                .map_err(|()| Conflict)
                .map(|key| key.map(str::to_owned));
        }
        OfflineOpenRoute::CheckReservation => {}
    }

    if offline_open_reserved(
        observed_workspace(workspace),
        observed_tree(tree),
        &unmaterialized_branch,
        journal(startup),
        lease.is_some_and(|lease| offline_startup_unclaimed(lease, UNCLAIMED_STARTUP)),
        never_dispatched(agent),
    ) {
        Ok(None)
    } else {
        Err(Conflict)
    }
}

// formal: open — Construct the exact receipt and compare the stored source, Ready tree and original key. | cma_operation_runner::original_open::{compare_published_open_receipt, offline_published_checkout}
fn published_worktree_key<'a>(
    prior: &'a MemoryStartupPublication,
    agent: &Agent,
    tree: &Worktree,
) -> Result<Option<&'a str>, ()> {
    let proof = &prior.proof;
    let receipt = crate::sandbox::agent_work::OriginalOpenReceipt::from_startup(
        prior.lease.op_id.clone(),
        prior.lease.originating_fence(),
        proof,
        prior.event.appended_at.clone(),
    );
    let receipt = compare_published_open_receipt(
        receipt.as_ref(),
        agent.work.original_open.as_ref(),
        |stored, constructed| stored == constructed,
    );
    let key = prior
        .lease
        .effect_keys(agent.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let unmaterialized = format!("cma/{}", tree.name);
    let materialized = format!("{unmaterialized}-{key}");
    offline_published_checkout(PublishedCheckout {
        source: observed_tree(&prior.source_tree),
        ready: observed_tree(&prior.ready_tree),
        current: observed_tree(tree),
        proof: observed_proof(proof),
        expected: OpenKey {
            effect: key.as_str(),
            unmaterialized: &unmaterialized,
            materialized: &materialized,
        },
        agent: agent.id.as_str(),
        fence: prior.lease.op_fence,
        receipt,
    })
}

// formal: no decision — Apply the whole unclaimed reservation rule to the actual lease.
fn unclaimed_startup(lease: &ActiveOpLease) -> bool {
    offline_startup_unclaimed(observed_lease(lease), UNCLAIMED_STARTUP)
}

// formal: no decision — Project every retained dispatch and recovery field from the original Agent.
fn never_dispatched(agent: &Agent) -> bool {
    offline_no_dispatch(OfflineDispatch {
        original_open: agent.work.original_open.is_some(),
        work_lease: agent.work.lease.is_some(),
        work_receipts: !agent.work.receipts.is_empty(),
        cleanup_debt: !agent.work.cleanup_debt.is_empty(),
        cleanup_hold: agent.work.cleanup_not_before.is_some(),
        restart_order: agent.work.pre_restart_command_order.is_some(),
        skills: agent.work.resolved_skills.is_some(),
        warm_conversation: agent.work.warm_conversation_id.is_some(),
        live_skills: !agent.work.live_skills.is_empty(),
        recovered_trees: !agent.work.worktree_recoveries.is_empty(),
        ready: agent.ready_at.is_some(),
        conversation: agent.conversation.conversation_id.is_some(),
        generation: agent.conversation.runtime_generation.is_some(),
        active_turn: agent.conversation.active_turn.is_some(),
        operation: agent.conversation.operation.is_some(),
        queued: !agent.conversation.queued_messages.is_empty(),
    })
}
