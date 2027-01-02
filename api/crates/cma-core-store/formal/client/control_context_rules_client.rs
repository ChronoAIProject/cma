use cma_core_store::operation_rules::control_context_rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

pub fn check_control_target() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let a = ControlIdentity { agent: "a", owner: "a", worktree: "a", workspace: "a", sandbox: "a" };
    let result = control_target(a, ControlIdentity { agent: "b", owner: "b", ..a }, 0, 0);
    assert(result is WrongKey); // checks control_target_result with control_context_rules_client::check_control_target in control_context_rules::target_checks_precede_parent_reads
    let result = control_target(a, ControlIdentity { owner: "b", sandbox: "b", ..a }, 0, 0);
    assert(result is NotFound);
    let result = control_target(a, ControlIdentity { sandbox: "b", ..a }, 0, 7);
    assert(result is InvalidCounter);
    let result = control_target(a, a, 7, 0);
    assert(result is InvalidCounter);
    let result = control_target(a, ControlIdentity { worktree: "b", ..a }, 7, 7);
    assert(result is Conflict);
    let result = control_target(a, ControlIdentity { workspace: "b", ..a }, 7, 7);
    assert(result is Conflict);
    let result = control_target(a, ControlIdentity { sandbox: "b", ..a }, 7, 7);
    assert(result is Conflict);
    let result = control_target(a, a, 7, 7);
    assert(result is Exact);
}

pub fn check_control_parent_links() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let a = ControlIdentity { agent: "a", owner: "a", worktree: "a", workspace: "a", sandbox: "a" };
    let p = ControlParents {
        worktree: "a", worktree_agent: Some("a"), worktree_owner: "a", worktree_workspace: "a",
        worktree_sandbox: "a", workspace: "a", workspace_owner: "a", workspace_sandbox: "a",
        sandbox: "a", sandbox_owner: "a",
    };
    let wrong_sandbox_owner = control_parent_links(a, ControlParents { sandbox_owner: "b", ..p });
    assert(!wrong_sandbox_owner); // checks control_parent_links_result with control_context_rules_client::check_control_parent_links in control_context_rules::each_link_and_owner_must_match_the_agent_row
    let valid = control_parent_links(a, p);
    let wrong_worktree = control_parent_links(a, ControlParents { worktree: "b", ..p });
    let no_agent = control_parent_links(a, ControlParents { worktree_agent: None, ..p });
    let wrong_agent = control_parent_links(a, ControlParents { worktree_agent: Some("b"), ..p });
    let wrong_worktree_owner = control_parent_links(a, ControlParents { worktree_owner: "b", ..p });
    let wrong_worktree_workspace = control_parent_links(a, ControlParents { worktree_workspace: "b", ..p });
    let wrong_worktree_sandbox = control_parent_links(a, ControlParents { worktree_sandbox: "b", ..p });
    let wrong_workspace = control_parent_links(a, ControlParents { workspace: "b", ..p });
    let wrong_workspace_owner = control_parent_links(a, ControlParents { workspace_owner: "b", ..p });
    let wrong_workspace_sandbox = control_parent_links(a, ControlParents { workspace_sandbox: "b", ..p });
    let wrong_sandbox = control_parent_links(a, ControlParents { sandbox: "b", ..p });
    assert(valid && !wrong_worktree && !no_agent && !wrong_agent && !wrong_worktree_owner
        && !wrong_worktree_workspace && !wrong_worktree_sandbox && !wrong_workspace
        && !wrong_workspace_owner && !wrong_workspace_sandbox && !wrong_sandbox);
}

pub fn check_control_worker_parent_reads() {
    let first = worker_parent_reads::<u8, u8, u8, u8>(Ok(None), Err(2), Err(3));
    assert(first == Err(WorkerParentFailure::Missing)); // checks control_worker_parent_reads_result with control_context_rules_client::check_control_worker_parent_reads in control_context_rules::joined_parent_reads_keep_first_refusal
    let sandbox = worker_parent_reads::<u8, u8, u8, u8>(Err(1), Ok(None), Err(3));
    let workspace = worker_parent_reads::<u8, u8, u8, u8>(Ok(Some(7)), Err(2), Err(3));
    let worktree = worker_parent_reads::<u8, u8, u8, u8>(Ok(Some(7)), Ok(Some(8)), Err(3));
    let exact = worker_parent_reads::<u8, u8, u8, u8>(Ok(Some(7)), Ok(Some(8)), Ok(Some(9)));
    assert(sandbox == Err(WorkerParentFailure::Read(1)));
    assert(workspace == Err(WorkerParentFailure::Read(2)));
    assert(worktree == Err(WorkerParentFailure::Read(3)));
    assert(exact == Ok((7, 8, 9)));
}

pub fn check_control_worker_checkout(
    branch: &str, path: &str, other: &str,
)
    requires path@ != other@,
{
    proof { reveal_strlit(""); reveal_strlit("launch"); reveal_strlit("other"); }
    let same = ControlCheckout {
        path, canonical_path: path, branch, legacy_branch: branch,
        resolved_commit: None, base_commit: "", agent_origin: Some("launch"),
        sandbox_origin: Some("launch"), no_runtime_effects: true,
    };
    let used = worker_checkout(ControlCheckout { no_runtime_effects: false, ..same });
    assert(!used); // checks control_worker_checkout_result with control_context_rules_client::check_control_worker_checkout in control_context_rules::checkout_preserves_links_and_the_exact_unused_exception
    let exact = worker_checkout(same);
    let different_path = worker_checkout(ControlCheckout { path: other, ..same });
    let other_operation = worker_checkout(ControlCheckout { sandbox_origin: Some("other"), ..same });
    let no_origin = worker_checkout(ControlCheckout { agent_origin: None, ..same });
    let exact_commit = worker_checkout(ControlCheckout {
        base_commit: "other", resolved_commit: Some("other"), no_runtime_effects: false, ..same
    });
    assert(exact && !different_path && !other_operation && !no_origin && exact_commit);
}

pub fn check_control_worker_context_hold() {
    let rotate = worker_context_hold(SandboxStatus::Rotating, Some(false), true);
    assert(rotate is RuntimeUpdate); // checks control_worker_context_hold_result with control_context_rules_client::check_control_worker_context_hold in control_context_rules::rotation_precedes_the_checkpoint_hold
    let observe = worker_context_hold(SandboxStatus::Rotating, None, true);
    let checkpoint = worker_context_hold(SandboxStatus::Rotating, Some(true), true);
    let active = worker_context_hold(SandboxStatus::Active, None, true);
    let ready = worker_context_hold(SandboxStatus::Active, None, false);
    assert(observe is CheckRestoredConnection && checkpoint is Checkpoint
        && active is Checkpoint && ready is Ready);
}

}
