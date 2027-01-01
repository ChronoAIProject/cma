//! Decide when a Restart has opened its Agent again and what the ready Agent gets.
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus},
};

use crate::{
    agent_control_lineage::rules::stored_text,
    agent_control_transaction::restart_rollback::rules::RestartedFrom,
    agent_restart_dispatch::rules::{EffectOrigin, RestartEffect},
    agent_restart_predecessor::rules::times_ordered,
    agent_worker_transaction::publication_parents::rules::JudgedLineage,
    restart_ready_custody::RestartReadyGuards,
};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the runtime answered to a Restart.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReopenReply<'a> {
    pub authority: u64,
    pub key: &'a str,
    pub slot: &'a str,
    pub conversation: &'a str,
    pub origin: EffectOrigin<'a>,
}

/// The Agent that a Restart must open.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReopenedAgent<'a> {
    pub id: &'a str,
    pub workspace: &'a str,
    pub conversation: Option<&'a str>,
    pub stop: Option<&'a str>,
    pub active_turn: Option<u64>,
}

/// The parents of a restarting Agent as the transaction reads them.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ReopenParents {
    pub sandbox: SandboxStatus,
    pub workspace: WorkspaceStatus,
    pub worktree: WorktreeStatus,
    pub worktree_revision: u64,
}

// Rule — Two effects ran under the same authority only when every part of it is equal.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures restart_ready_origin_rule(left, right, same)))]
pub fn same_origin(left: &EffectOrigin<'_>, right: &EffectOrigin<'_>) -> bool {
    let workspace = match (left.workspace, right.workspace) {
        (Some(left), Some(right)) => left == right,
        (None, None) => true,
        _ => false,
    };
    left.fence == right.fence
        && left.sandbox == right.sandbox
        && left.generation == right.generation
        && left.home == right.home
        && left.boot == right.boot
        && workspace
}

// Rule — Only the reply to the pinned effect of this executing Restart, for this Agent and at the fence of its lease, opens the Agent again.
#[cfg_attr(verus_keep_ghost, verus_spec(answered =>
    requires sealed.requires(()), forall |yes: bool| !(#[trigger] sealed.ensures((), yes) && sealed.ensures((), !yes)),
    ensures restart_ready_reply_rule(lease, agent, key, effect, reply, sealed, answered),
))]
pub fn restart_answered<F: FnOnce() -> bool>(
    lease: &LeaseObservation<'_>,
    agent: &ReopenedAgent<'_>,
    key: &str,
    effect: &RestartEffect<'_>,
    reply: &ReopenReply<'_>,
    sealed: F,
) -> bool {
    let executing = matches!(lease.kind, MajorOpKind::RestartAgent)
        && matches!(lease.phase, OpExecPhase::Executing)
        && lease.fence != 0;
    let answered = reply.authority == lease.fence
        && reply.slot == agent.id
        && reply.key == key
        && reply.origin.fence == lease.origin
        && stored_text(reply.origin.workspace, agent.workspace);
    let pinned = effect.operation == lease.id
        && effect.write_fence == lease.fence
        && same_origin(&effect.origin, &reply.origin)
        && effect.key == reply.key
        && effect.attachment_key == reply.key;
    executing && answered && pinned && sealed()
}

// Rule — A Restart is published only for its unchanged Agent, without a Stop or a turn, under an active Sandbox, a ready Workspace and the ready Worktree that it came from.
#[cfg_attr(verus_keep_ghost, verus_spec(idle => ensures restart_ready_idle_rule(same_agent, agent, parents, worktree_revision, idle)))]
pub fn restart_idle(
    same_agent: bool,
    agent: &ReopenedAgent<'_>,
    parents: &ReopenParents,
    worktree_revision: u64,
) -> bool {
    same_agent
        && agent.stop.is_none()
        && agent.active_turn.is_none()
        && parents.worktree_revision == worktree_revision
        && matches!(parents.sandbox, SandboxStatus::Active)
        && matches!(parents.workspace, WorkspaceStatus::Ready)
        && matches!(parents.worktree, WorktreeStatus::Ready)
}

// Rule — The runtime opened the conversation that the Restart came from, on the same runtime, and the pinned dispatch still stands.
#[cfg_attr(verus_keep_ghost, verus_spec(continues =>
    requires retained.requires(()), pinned.requires(()),
        forall |yes: bool| !(#[trigger] retained.ensures((), yes) && retained.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] pinned.ensures((), yes) && pinned.ensures((), !yes)),
    ensures restart_ready_source_rule(agent, source, reply, effect, retained, pinned, continues),
))]
pub fn restart_continues<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    agent: &ReopenedAgent<'_>,
    source: &RestartedFrom<'_>,
    reply: &ReopenReply<'_>,
    effect: &RestartEffect<'_>,
    retained: F,
    pinned: G,
) -> bool {
    let same_runtime = reply.origin.sandbox == source.sandbox
        && reply.origin.generation == source.generation
        && reply.origin.boot == source.boot
        && reply.origin.home == source.home;
    let same_conversation = reply.conversation == source.conversation
        && stored_text(agent.conversation, reply.conversation)
        && stored_text(effect.resume, source.conversation);
    same_runtime && same_conversation && retained() && pinned()
}

// Rule — A Restart is published under its renewed lease, over no higher fence, and at a readable time that is not before the last change of the Agent.
#[cfg_attr(verus_keep_ghost, verus_spec(publishable => ensures restart_ready_time_rule(renewed, held, fence, updated, published, publishable)))]
pub fn restart_publishable(
    renewed: bool,
    held: u64,
    fence: u64,
    updated: Option<u64>,
    published: Option<u64>,
) -> bool {
    renewed && held <= fence && times_ordered(updated, published)
}

// Rule — The opened conversation and the ready Agent get the next two places of the log.
#[cfg_attr(verus_keep_ghost, verus_spec(entries => ensures restart_ready_entries_rule(last, entries)))]
pub fn ready_entries(last: u64) -> Option<(u64, u64)> {
    let ready = last.checked_add(2)?;
    Some((ready - 1, ready))
}

// Rule — A worker publication finishes a Restart only when it makes a restarting Agent ready.
#[cfg_attr(verus_keep_ghost, verus_spec(finishes => ensures restart_ready_step_rule(current, next, finishes)))]
pub fn finishes_restart(current: AgentStatus, next: AgentStatus) -> bool {
    matches!(current, AgentStatus::Restarting) && matches!(next, AgentStatus::Ready)
}

// Rule — A finished Restart keeps the written Agent, parents that the worker judged authorized and that passed both checks, and the runtime that it came from.
#[cfg_attr(verus_keep_ghost, verus_spec(held =>
    requires written.requires(()), retained.requires(()),
        forall |yes: bool| !(#[trigger] written.ensures((), yes) && written.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] retained.ensures((), yes) && retained.ensures((), !yes)),
    ensures restart_ready_hold_rule(lineage, guards, written, retained, held),
))]
pub fn finished_parents_hold<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    lineage: JudgedLineage,
    guards: &RestartReadyGuards,
    written: F,
    retained: G,
) -> bool {
    matches!(lineage, JudgedLineage::Authorized)
        && guards.parent
        && guards.checkout
        && written()
        && retained()
}
