use cma_core_store::{
    agent_control_transaction::restart_rollback::rules::RestartedFrom,
    agent_restart_dispatch::rules::{EffectOrigin, RestartEffect},
    agent_worker_transaction::{
        publication_parents::rules::JudgedLineage, restart_ready::rules::*,
    },
    restart_ready_custody::RestartReadyGuards,
};
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind, OpExecPhase},
    status::{AgentStatus, SandboxStatus, WorkspaceStatus, WorktreeStatus},
};
use vstd::prelude::*;

verus! {

fn two_effects_share_one_authority_only_with_every_part() {
    proof {
        reveal_strlit("sandbox"); reveal_strlit("home"); reveal_strlit("boot"); reveal_strlit("workspace"); reveal_strlit("other");
    }
    let origin = EffectOrigin { fence: 8, sandbox: "sandbox", generation: 12, home: "home", boot: "boot", workspace: Some("workspace") };
    let unnamed = EffectOrigin { workspace: None, ..origin };
    let same = same_origin(&origin, &origin);
    let both_unnamed = same_origin(&unnamed, &unnamed);
    let fence = same_origin(&origin, &EffectOrigin { fence: 7, ..origin });
    let sandbox = same_origin(&origin, &EffectOrigin { sandbox: "other", ..origin });
    let generation = same_origin(&origin, &EffectOrigin { generation: 13, ..origin });
    let home = same_origin(&origin, &EffectOrigin { home: "other", ..origin });
    let boot = same_origin(&origin, &EffectOrigin { boot: "other", ..origin });
    let workspace = same_origin(&origin, &EffectOrigin { workspace: Some("other"), ..origin });
    let absent = same_origin(&origin, &unnamed);
    assert(same && both_unnamed && !fence && !sandbox && !generation && !home && !boot && !workspace && !absent); // checks restart_ready_origin_rule with restart_ready_client::two_effects_share_one_authority_only_with_every_part in restart_ready::two_effects_share_one_authority_only_with_every_part
}

fn only_the_reply_to_the_pinned_restart_opens_the_agent() {
    proof {
        reveal_strlit("operation"); reveal_strlit("effect"); reveal_strlit("agent"); reveal_strlit("workspace"); reveal_strlit("conversation");
        reveal_strlit("sandbox"); reveal_strlit("home"); reveal_strlit("boot"); reveal_strlit("other");
    }
    let lease = LeaseObservation { id: "operation", kind: MajorOpKind::RestartAgent, fence: 9, owner: "member", until_ms: 1, deadline_ms: 1, phase: OpExecPhase::Executing, origin: 8 };
    let agent = ReopenedAgent { id: "agent", workspace: "workspace", conversation: Some("conversation"), stop: None, active_turn: None };
    let origin = EffectOrigin { fence: 8, sandbox: "sandbox", generation: 12, home: "home", boot: "boot", workspace: Some("workspace") };
    let effect = RestartEffect {
        operation: "operation", write_fence: 9, origin, key: "effect", slot: "agent", conversation: "conversation", payload: "payload",
        attachment_key: "effect", attachment_slot: "agent", attachment_request: "request", resume: Some("conversation"), stream: None,
    };
    let reply = ReopenReply { authority: 9, key: "effect", slot: "agent", conversation: "conversation", origin };
    let foreign = EffectOrigin { workspace: Some("other"), ..origin };
    let earlier = EffectOrigin { fence: 7, ..origin };
    let answered = restart_answered(&lease, &agent, "effect", &effect, &reply, || -> (r: bool) ensures r { true });
    let unsealed = restart_answered(&lease, &agent, "effect", &effect, &reply, || -> (r: bool) ensures !r { false });
    let stop = restart_answered(&LeaseObservation { kind: MajorOpKind::StopAgent, ..lease }, &agent, "effect", &effect, &reply, || -> (r: bool) ensures r { true });
    let fencing = restart_answered(&LeaseObservation { phase: OpExecPhase::FencingRollback, ..lease }, &agent, "effect", &effect, &reply, || -> (r: bool) ensures r { true });
    let unfenced = restart_answered(&LeaseObservation { fence: 0, ..lease }, &agent, "effect", &RestartEffect { write_fence: 0, ..effect }, &ReopenReply { authority: 0, ..reply }, || -> (r: bool) ensures r { true });
    let authority = restart_answered(&lease, &agent, "effect", &effect, &ReopenReply { authority: 8, ..reply }, || -> (r: bool) ensures r { true });
    let slot = restart_answered(&lease, &agent, "effect", &effect, &ReopenReply { slot: "other", ..reply }, || -> (r: bool) ensures r { true });
    let key = restart_answered(&lease, &agent, "other", &effect, &reply, || -> (r: bool) ensures r { true });
    let first = restart_answered(&lease, &agent, "effect", &RestartEffect { origin: earlier, ..effect }, &ReopenReply { origin: earlier, ..reply }, || -> (r: bool) ensures r { true });
    let workspace = restart_answered(&lease, &agent, "effect", &RestartEffect { origin: foreign, ..effect }, &ReopenReply { origin: foreign, ..reply }, || -> (r: bool) ensures r { true });
    let operation = restart_answered(&lease, &agent, "effect", &RestartEffect { operation: "other", ..effect }, &reply, || -> (r: bool) ensures r { true });
    let fence = restart_answered(&lease, &agent, "effect", &RestartEffect { write_fence: 8, ..effect }, &reply, || -> (r: bool) ensures r { true });
    let boot = restart_answered(&lease, &agent, "effect", &RestartEffect { origin: EffectOrigin { boot: "other", ..origin }, ..effect }, &reply, || -> (r: bool) ensures r { true });
    let pinned = restart_answered(&lease, &agent, "effect", &RestartEffect { key: "other", ..effect }, &reply, || -> (r: bool) ensures r { true });
    let attached = restart_answered(&lease, &agent, "effect", &RestartEffect { attachment_key: "other", ..effect }, &reply, || -> (r: bool) ensures r { true });
    assert(answered && !unsealed && !stop && !fencing && !unfenced && !authority && !slot && !key && !first && !workspace && !operation && !fence && !boot && !pinned && !attached); // checks restart_ready_reply_rule with restart_ready_client::only_the_reply_to_the_pinned_restart_opens_the_agent in restart_ready::only_the_reply_to_the_pinned_restart_is_admitted
}

fn only_an_idle_agent_under_ready_parents_is_published() {
    let agent = ReopenedAgent { id: "agent", workspace: "workspace", conversation: None, stop: None, active_turn: None };
    let parents = ReopenParents { sandbox: SandboxStatus::Active, workspace: WorkspaceStatus::Ready, worktree: WorktreeStatus::Ready, worktree_revision: 1 };
    let idle = restart_idle(true, &agent, &parents, 1);
    let changed = restart_idle(false, &agent, &parents, 1);
    let stopping = restart_idle(true, &ReopenedAgent { stop: Some("owner"), ..agent }, &parents, 1);
    let working = restart_idle(true, &ReopenedAgent { active_turn: Some(1), ..agent }, &parents, 1);
    let sandbox = restart_idle(true, &agent, &ReopenParents { sandbox: SandboxStatus::Reviving, ..parents }, 1);
    let workspace = restart_idle(true, &agent, &ReopenParents { workspace: WorkspaceStatus::Removing, ..parents }, 1);
    let worktree = restart_idle(true, &agent, &ReopenParents { worktree: WorktreeStatus::Creating, ..parents }, 1);
    let revision = restart_idle(true, &agent, &parents, 2);
    assert(idle && !changed && !stopping && !working && !sandbox && !workspace && !worktree && !revision); // checks restart_ready_idle_rule with restart_ready_client::only_an_idle_agent_under_ready_parents_is_published in restart_ready::a_restart_is_published_only_under_ready_parents
}

fn only_the_conversation_and_the_runtime_that_it_left_continue() {
    proof {
        reveal_strlit("conversation"); reveal_strlit("sandbox"); reveal_strlit("home"); reveal_strlit("boot"); reveal_strlit("other");
    }
    let agent = ReopenedAgent { id: "agent", workspace: "workspace", conversation: Some("conversation"), stop: None, active_turn: None };
    let source = RestartedFrom { operation: "operation", sandbox: "sandbox", generation: 12, boot: "boot", home: "home", worktree_revision: 1, conversation: "conversation" };
    let origin = EffectOrigin { fence: 8, sandbox: "sandbox", generation: 12, home: "home", boot: "boot", workspace: Some("workspace") };
    let reply = ReopenReply { authority: 9, key: "effect", slot: "agent", conversation: "conversation", origin };
    let effect = RestartEffect {
        operation: "operation", write_fence: 9, origin, key: "effect", slot: "agent", conversation: "conversation", payload: "payload",
        attachment_key: "effect", attachment_slot: "agent", attachment_request: "request", resume: Some("conversation"), stream: None,
    };
    let continues = restart_continues(&agent, &source, &reply, &effect, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let moved = restart_continues(&agent, &source, &reply, &effect, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true });
    let repinned = restart_continues(&agent, &source, &reply, &effect, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false });
    let sandbox = restart_continues(&agent, &RestartedFrom { sandbox: "other", ..source }, &reply, &effect, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let generation = restart_continues(&agent, &RestartedFrom { generation: 11, ..source }, &reply, &effect, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let boot = restart_continues(&agent, &RestartedFrom { boot: "other", ..source }, &reply, &effect, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let home = restart_continues(&agent, &RestartedFrom { home: "other", ..source }, &reply, &effect, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let opened = restart_continues(&agent, &source, &ReopenReply { conversation: "other", ..reply }, &effect, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let present = restart_continues(&ReopenedAgent { conversation: None, ..agent }, &source, &reply, &effect, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let resumed = restart_continues(&agent, &source, &reply, &RestartEffect { resume: Some("other"), ..effect }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let unresumed = restart_continues(&agent, &source, &reply, &RestartEffect { resume: None, ..effect }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    assert(continues && !moved && !repinned && !sandbox && !generation && !boot && !home && !opened && !present && !resumed && !unresumed); // checks restart_ready_source_rule with restart_ready_client::only_the_conversation_and_the_runtime_that_it_left_continue in restart_ready::a_restart_is_published_only_for_the_agent_that_it_left
}

fn a_restart_is_published_in_order_under_its_lease() {
    let now = restart_publishable(true, 9, 9, Some(5), Some(5));
    let later = restart_publishable(true, 8, 9, Some(5), Some(6));
    let lost = restart_publishable(false, 9, 9, Some(5), Some(5));
    let higher = restart_publishable(true, 10, 9, Some(5), Some(5));
    let early = restart_publishable(true, 9, 9, Some(5), Some(4));
    let unchanged = restart_publishable(true, 9, 9, None, Some(5));
    let undated = restart_publishable(true, 9, 9, Some(5), None);
    assert(now && later && !lost && !higher && !early && !unchanged && !undated); // checks restart_ready_time_rule with restart_ready_client::a_restart_is_published_in_order_under_its_lease in restart_ready::each_step_of_a_reopened_agent_has_its_own_answer
}

fn a_ready_agent_takes_the_next_two_places() {
    let next = ready_entries(2);
    let last = ready_entries(u64::MAX - 2);
    let full = ready_entries(u64::MAX - 1);
    assert(next == Some((3u64, 4u64)) && last == Some(((u64::MAX - 1) as u64, u64::MAX)) && full is None); // checks restart_ready_entries_rule with restart_ready_client::a_ready_agent_takes_the_next_two_places in restart_ready::each_step_of_a_reopened_agent_has_its_own_answer
}

fn only_a_restarting_agent_that_is_ready_ends_its_restart() {
    let finishes = finishes_restart(AgentStatus::Restarting, AgentStatus::Ready);
    let stopping = finishes_restart(AgentStatus::Restarting, AgentStatus::Stopping);
    let starting = finishes_restart(AgentStatus::Starting, AgentStatus::Ready);
    assert(finishes && !stopping && !starting); // checks restart_ready_step_rule with restart_ready_client::only_a_restarting_agent_that_is_ready_ends_its_restart in restart_ready::each_step_of_a_reopened_agent_has_its_own_answer
}

fn a_finished_restart_holds_every_parent() {
    let guards = RestartReadyGuards { parent: true, checkout: true };
    let held = finished_parents_hold(JudgedLineage::Authorized, &guards, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let other = finished_parents_hold(JudgedLineage::Authorized, &guards, || -> (r: bool) ensures !r { false }, || -> (r: bool) ensures r { true });
    let moved = finished_parents_hold(JudgedLineage::Authorized, &guards, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures !r { false });
    let rejected = finished_parents_hold(JudgedLineage::Rejected { workspace_foreign: false }, &guards, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let parent = finished_parents_hold(JudgedLineage::Authorized, &RestartReadyGuards { parent: false, checkout: true }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    let checkout = finished_parents_hold(JudgedLineage::Authorized, &RestartReadyGuards { parent: true, checkout: false }, || -> (r: bool) ensures r { true }, || -> (r: bool) ensures r { true });
    assert(held && !other && !moved && !rejected && !parent && !checkout); // checks restart_ready_hold_rule with restart_ready_client::a_finished_restart_holds_every_parent in restart_ready::a_finished_restart_needs_every_observed_parent
}

/// The same inputs have one answer.
proof fn restart_answered_has_one_answer<F: FnOnce() -> bool>(
    lease: &LeaseObservation<'_>, agent: &ReopenedAgent<'_>, key: &str, effect: &RestartEffect<'_>, reply: &ReopenReply<'_>, sealed: F, one: bool, other: bool,
)
    requires
        sealed.requires(()), forall |yes: bool| !(#[trigger] sealed.ensures((), yes) && sealed.ensures((), !yes)),
        restart_ready_reply_rule(lease, agent, key, effect, reply, sealed, one),
        restart_ready_reply_rule(lease, agent, key, effect, reply, sealed, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn restart_continues_has_one_answer<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    agent: &ReopenedAgent<'_>, source: &RestartedFrom<'_>, reply: &ReopenReply<'_>, effect: &RestartEffect<'_>, retained: F, pinned: G, one: bool, other: bool,
)
    requires
        retained.requires(()), pinned.requires(()),
        forall |yes: bool| !(#[trigger] retained.ensures((), yes) && retained.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] pinned.ensures((), yes) && pinned.ensures((), !yes)),
        restart_ready_source_rule(agent, source, reply, effect, retained, pinned, one),
        restart_ready_source_rule(agent, source, reply, effect, retained, pinned, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn finished_parents_hold_has_one_answer<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    lineage: JudgedLineage, guards: &RestartReadyGuards, written: F, retained: G, one: bool, other: bool,
)
    requires
        written.requires(()), retained.requires(()),
        forall |yes: bool| !(#[trigger] written.ensures((), yes) && written.ensures((), !yes)),
        forall |yes: bool| !(#[trigger] retained.ensures((), yes) && retained.ensures((), !yes)),
        restart_ready_hold_rule(lineage, guards, written, retained, one),
        restart_ready_hold_rule(lineage, guards, written, retained, other),
    ensures
        one == other,
{
}

}
