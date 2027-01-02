use cma_core_store::operation_rules::control_context_rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

fn a_stored_text_is_present_and_equal(text: &str, other: &str)
    requires text@ != other@,
{
    let same = stored_text(Some(text), text);
    let foreign = stored_text(Some(other), text);
    let missing = stored_text(None, text);
    assert(same && !foreign && !missing); // checks lineage_text_rule with control_context_rules_client::a_stored_text_is_present_and_equal in control_context_rules::stored_text_requires_presence_and_equality
}

fn parents_name_their_agent(id: &str, other: &str)
    requires id@ != other@,
{
    let agent = ControlSubject { agent: id, worktree: id, workspace: id, sandbox: id, owner: id };
    let tree = WorktreeRow { id, agent: Some(id), workspace: id, sandbox: id, owner: id };
    let parents = ParentRows { worktree: tree, workspace: (id, id, id), sandbox: (id, id) };
    let exact = parents_match(&agent, &parents);
    let free = parents_match(&agent, &ParentRows { worktree: WorktreeRow { agent: None, ..tree }, ..parents });
    let moved = parents_match(&agent, &ParentRows { workspace: (id, other, id), ..parents });
    let foreign = parents_match(&agent, &ParentRows { sandbox: (id, other), ..parents });
    assert(exact && !free && !moved && !foreign); // checks parent_lineage_rule with control_context_rules_client::parents_name_their_agent in control_context_rules::each_link_and_owner_must_match_the_agent_row
}

fn a_receipt_names_one_agent(agent: &str, other: &str)
    requires agent@ != other@,
{
    let own = ControlSubject { agent, worktree: agent, workspace: agent, sandbox: agent, owner: agent };
    let same = receipt_subject_matches(&own, &own, 7, 7);
    let earlier = receipt_subject_matches(&own, &own, 0, 7);
    let later = receipt_subject_matches(&own, &own, 8, 7);
    let negative = receipt_subject_matches(&own, &own, -1, 7);
    let owner = receipt_subject_matches(&ControlSubject { owner: other, ..own }, &own, 7, 7);
    let sandbox = receipt_subject_matches(&ControlSubject { sandbox: other, ..own }, &own, 7, 7);
    assert(same && earlier && !later && !negative && !owner && !sandbox); // checks receipt_subject_rule with control_context_rules_client::a_receipt_names_one_agent in control_context_rules::receipt_subject_requires_exact_links_and_revision
}

fn check_target_refusal() {
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    let a = ControlSubject { agent: "a", owner: "a", worktree: "a", workspace: "a", sandbox: "a" };
    let wrong_key = target_refusal(&a, (0, 0), &ControlSubject { agent: "b", owner: "b", ..a });
    assert(wrong_key == Some(TargetRefusal::Identity)); // checks target_refusal_rule with control_context_rules_client::check_target_refusal in control_context_rules::target_checks_precede_parent_reads
    let wrong_owner = target_refusal(&a, (0, 0), &ControlSubject { owner: "b", sandbox: "b", ..a });
    let wrong_revision = target_refusal(&a, (0, 7), &ControlSubject { sandbox: "b", ..a });
    let wrong_fence = target_refusal(&a, (7, 0), &a);
    let wrong_worktree = target_refusal(&a, (7, 7), &ControlSubject { worktree: "b", ..a });
    let wrong_workspace = target_refusal(&a, (7, 7), &ControlSubject { workspace: "b", ..a });
    let wrong_sandbox = target_refusal(&a, (7, 7), &ControlSubject { sandbox: "b", ..a });
    let exact = target_refusal(&a, (7, 7), &a);
    assert(wrong_owner == Some(TargetRefusal::Owner));
    assert(wrong_revision == Some(TargetRefusal::Counters) && wrong_fence == Some(TargetRefusal::Counters));
    assert(wrong_worktree == Some(TargetRefusal::Lineage) && wrong_workspace == Some(TargetRefusal::Lineage)
        && wrong_sandbox == Some(TargetRefusal::Lineage) && exact is None);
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
