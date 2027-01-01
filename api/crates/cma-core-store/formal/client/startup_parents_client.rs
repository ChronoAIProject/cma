use cma_core_store::agent_worker_transaction::startup_parents::rules::*;
use cma_sandbox_domain::status::{SandboxStatus, WorkspaceStatus, WorktreeStatus};
use vstd::prelude::*;

verus! {

fn parents<'a>(owner: &'a str, sandbox_status: SandboxStatus) -> (parents: StartingParents<'a>)
    ensures parents == (StartingParents {
        agent: "a", agent_owner: "o", sandbox: "s", sandbox_owner: "o", sandbox_status, has_runtime: true,
        workspace: "w", workspace_sandbox: "s", workspace_status: WorkspaceStatus::Ready,
        worktree_agent: Some("a"), worktree_owner: owner, worktree_sandbox: "s", worktree_workspace: "w",
        worktree_status: WorktreeStatus::Creating,
    }),
{
    StartingParents {
        agent: "a", agent_owner: "o", sandbox: "s", sandbox_owner: "o", sandbox_status, has_runtime: true,
        workspace: "w", workspace_sandbox: "s", workspace_status: WorkspaceStatus::Ready,
        worktree_agent: Some("a"), worktree_owner: owner, worktree_sandbox: "s", worktree_workspace: "w",
        worktree_status: WorktreeStatus::Creating,
    }
}

fn an_agent_starts_only_below_its_live_parents() {
    proof { reveal_strlit("o"); reveal_strlit("other"); }
    let live = parents_live(&parents("o", SandboxStatus::Active));
    let pausing = parents_live(&parents("o", SandboxStatus::Pausing));
    let foreign = parents_live(&parents("other", SandboxStatus::Active));
    assert(live && !pausing && !foreign); // checks starting_parents_rule with startup_parents_client::an_agent_starts_only_below_its_live_parents in startup_parents::an_agent_starts_only_below_its_live_parents
}

fn a_foreign_workspace_is_only_reported() {
    proof { reveal_strlit("o"); reveal_strlit("other"); }
    let own = owned_commit("o", "o", true);
    let foreign = owned_commit("other", "o", true);
    let unresolved = owned_commit("o", "o", false);
    assert(own && !foreign && !unresolved); // checks starting_commit_rule with startup_parents_client::a_foreign_workspace_is_only_reported in startup_parents::a_foreign_workspace_is_only_reported
}

fn a_parent_lease_has_a_readable_fence() {
    let absent = parent_lease_fence(ParentLease::Absent);
    let held = parent_lease_fence(ParentLease::Fence(7));
    let negative = parent_lease_fence(ParentLease::Fence(-1));
    let unreadable = parent_lease_fence(ParentLease::Unreadable);
    assert(absent == Ok::<Option<u64>, ParentLeaseRefusal>(None) && held == Ok::<Option<u64>, ParentLeaseRefusal>(Some(7)) && negative is Err && unreadable is Err); // checks parent_lease_rule with startup_parents_client::a_parent_lease_has_a_readable_fence in startup_parents::a_parent_lease_has_a_readable_fence
}

fn a_claim_keeps_its_commit() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let same = parents_unchanged(true, Some("a"), Some("a"));
    let moved = parents_unchanged(true, Some("a"), Some("bb"));
    let unresolved = parents_unchanged(true, None, Some("a"));
    let other = parents_unchanged(false, None, None);
    assert(same && !moved && !unresolved && !other); // checks parents_unchanged_rule with startup_parents_client::a_claim_keeps_its_commit in startup_parents::a_claim_keeps_its_commit
}

fn only_the_served_receiver_starts() {
    proof { reveal_strlit("m"); reveal_strlit("nn"); }
    let asked = NamedReceiver { agent: "a", member: "m", epoch: Some(4) };
    let other = NamedReceiver { agent: "a", member: "nn", epoch: Some(4) };
    let without = NamedReceiver { agent: "a", member: "m", epoch: None };
    let named = receiver_named(&asked, Some((&asked, 1)), 1);
    let moved = receiver_named(&asked, Some((&other, 1)), 1);
    let old = receiver_named(&asked, Some((&asked, 2)), 1);
    let unasked = receiver_named(&without, Some((&without, 1)), 1);
    let unowned = receiver_named(&without, None, 1);
    let unserved = receiver_named(&asked, None, 1);
    assert(named && !moved && !old && !unasked && unowned && !unserved); // checks startup_receiver_rule with startup_parents_client::only_the_served_receiver_starts in startup_parents::only_the_served_receiver_starts
}

}
