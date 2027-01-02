use cma_core_store::agent_worker_transaction::startup_ready::rules::*;
use cma_kit_mongo::guarded::{FenceCheck, TransitionOutcome};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

fn only_the_executing_start_is_proved() {
    proof { reveal_strlit("agent"); reveal_strlit("other"); reveal_strlit("effect"); }
    let start = AskedOpen {
        kind: MajorOpKind::StartAgent, phase: OpExecPhase::Executing,
        agent: "agent", effect: "effect", fence: 4, generation: None,
    };
    let proof = ProvedOpen { agent: "agent", effect: "effect", fence: 4, generation: 1 };
    let first = open_proved(&proof, &start);
    let next = open_proved(&ProvedOpen { generation: 8, ..proof }, &AskedOpen { generation: Some(7), ..start });
    let last = open_proved(&proof, &AskedOpen { generation: Some(u64::MAX), ..start });
    let skipped = open_proved(&ProvedOpen { generation: 2, ..proof }, &start);
    let stale = open_proved(&ProvedOpen { fence: 3, ..proof }, &start);
    let other = open_proved(&ProvedOpen { effect: "other", ..proof }, &start);
    let restart = open_proved(&proof, &AskedOpen { kind: MajorOpKind::RestartAgent, ..start });
    let ending = open_proved(&proof, &AskedOpen { phase: OpExecPhase::FencingRollback, ..start });
    assert("effect"@.len() != "other"@.len());
    assert(first && next && !last && !skipped && !stale && !other && !restart && !ending); // checks ready_open_rule with startup_ready_client::only_the_executing_start_is_proved in startup_ready::only_the_executing_start_is_proved
}

fn a_worktree_starts_at_the_resolved_commit() {
    proof {
        reveal_strlit(""); reveal_strlit("/tree"); reveal_strlit("branch"); reveal_strlit("commit");
        reveal_strlit("old");
    }
    let tree = CheckedOut { path: "/tree", branch: "branch", base: "commit" };
    let first = tree_opened(&tree, "/tree", "branch", Some("commit"), "");
    let kept = tree_opened(&tree, "/tree", "branch", Some("commit"), "commit");
    let moved = tree_opened(&tree, "/tree", "branch", Some("commit"), "old");
    let unresolved = tree_opened(&tree, "/tree", "branch", None, "");
    let elsewhere = tree_opened(&tree, "old", "branch", Some("commit"), "");
    let another = tree_opened(&tree, "/tree", "old", Some("commit"), "");
    let ahead = tree_opened(&tree, "/tree", "branch", Some("old"), "");
    assert("old"@.len() == 3 && "/tree"@.len() == 5 && "branch"@.len() == 6 && "commit"@.len() == 6);
    assert(first && kept && !moved && !unresolved && !elsewhere && !another && !ahead); // checks ready_tree_rule with startup_ready_client::a_worktree_starts_at_the_resolved_commit in startup_ready::a_worktree_starts_at_the_resolved_commit
}

fn a_changed_request_is_not_published() {
    proof {
        reveal_strlit("a"); reveal_strlit("bb"); reveal_strlit("ccc"); reveal_strlit("dddd");
        reveal_strlit("eeeee"); reveal_strlit("ffffff"); reveal_strlit("another");
    }
    let sent = OpenRequest {
        operation: "a", agent: "bb", workspace: "ccc", worktree: "dddd", base: "eeeee", digest: "ffffff",
    };
    let same = request_proved(true, &sent, &sent);
    let elsewhere = request_proved(false, &sent, &sent);
    let operation = request_proved(true, &OpenRequest { operation: "another", ..sent }, &sent);
    let agent = request_proved(true, &OpenRequest { agent: "another", ..sent }, &sent);
    let workspace = request_proved(true, &OpenRequest { workspace: "another", ..sent }, &sent);
    let worktree = request_proved(true, &OpenRequest { worktree: "another", ..sent }, &sent);
    let base = request_proved(true, &OpenRequest { base: "another", ..sent }, &sent);
    let digest = request_proved(true, &OpenRequest { digest: "another", ..sent }, &sent);
    assert("another"@.len() == 7 && "a"@.len() == 1 && "bb"@.len() == 2 && "ccc"@.len() == 3);
    assert("dddd"@.len() == 4 && "eeeee"@.len() == 5 && "ffffff"@.len() == 6);
    assert(same && !elsewhere && !operation && !agent && !workspace && !worktree && !base && !digest); // checks ready_request_rule with startup_ready_client::a_changed_request_is_not_published in startup_ready::a_changed_request_is_not_published
}

fn a_later_change_keeps_its_time() {
    let later = changed_later(Some(8), Some(7));
    let same = changed_later(Some(7), Some(7));
    let earlier = changed_later(Some(6), Some(7));
    let unread = changed_later(Some(6), None);
    let never = changed_later(None, None);
    assert(later && !same && !earlier && unread && !never); // checks ready_time_rule with startup_ready_client::a_later_change_keeps_its_time in startup_ready::a_later_change_keeps_its_time
}

fn a_later_fence_makes_a_claim_stale() {
    let current = fence_refusal(FenceCheck::Current);
    let stale = fence_refusal(FenceCheck::StaleFence);
    let ended = fence_refusal(FenceCheck::Superseded);
    assert(current is None && stale == Some(ReadyAnswer::StaleFence) && ended == Some(ReadyAnswer::Superseded)); // checks ready_fence_rule with startup_ready_client::a_later_fence_makes_a_claim_stale in startup_ready::a_later_fence_makes_a_claim_stale
}

fn a_missed_write_names_its_reason() {
    let applied = write_refusal(TransitionOutcome::Applied);
    let stale = write_refusal(TransitionOutcome::StaleFence);
    let ended = write_refusal(TransitionOutcome::Superseded);
    assert(applied is None && stale == Some(ReadyAnswer::StaleFence) && ended == Some(ReadyAnswer::Superseded)); // checks ready_write_rule with startup_ready_client::a_missed_write_names_its_reason in startup_ready::a_missed_write_names_its_reason
}

fn a_publication_ends_with_its_lease() {
    let released = finished(TransitionOutcome::Applied);
    let stale = finished(TransitionOutcome::StaleFence);
    let ended = finished(TransitionOutcome::Superseded);
    assert(released is Committed && stale is Superseded && ended is Superseded); // checks ready_end_rule with startup_ready_client::a_publication_ends_with_its_lease in startup_ready::a_publication_ends_with_its_lease
}

fn a_start_needs_its_open_its_texts_and_its_worktree() {
    proof { reveal_strlit(""); reveal_strlit("agent"); reveal_strlit("effect"); reveal_strlit("/tree"); reveal_strlit("branch"); reveal_strlit("commit"); reveal_strlit("old"); }
    let asked = AskedOpen { kind: MajorOpKind::StartAgent, phase: OpExecPhase::Executing, agent: "agent", effect: "effect", fence: 4, generation: None };
    let proof = ProvedOpen { agent: "agent", effect: "effect", fence: 4, generation: 1 };
    let tree = CheckedOut { path: "/tree", branch: "branch", base: "commit" };
    let expected = ExpectedTree { path: "/tree", branch: "branch", resolved: Some("commit"), stored: "" };
    assert("old"@.len() == 3 && "/tree"@.len() == 5);
    let all = ready_proved(&proof, &asked, true, true, &tree, &expected);
    let open = ready_proved(&ProvedOpen { fence: 3, ..proof }, &asked, true, true, &tree, &expected);
    let digest = ready_proved(&proof, &asked, false, true, &tree, &expected);
    let name = ready_proved(&proof, &asked, true, false, &tree, &expected);
    let elsewhere = ready_proved(&proof, &asked, true, true, &tree, &ExpectedTree { path: "old", ..expected });
    assert(all && !open && !digest && !name && !elsewhere); // checks ready_proof_rule with startup_ready_client::a_start_needs_its_open_its_texts_and_its_worktree in startup_ready::only_the_executing_start_is_proved
}

}
