use cma_operation_runner::agent_worktree_recovery::*;
use cma_sandbox_domain::{status::WorktreeStatus, SandboxModelError};
use vstd::prelude::*;

verus! {

pub fn check_recovery_operation(ceiling: &[u8], over: &[u8])
    requires ceiling@ == Seq::new(128, |_: int| b'a'), over@ == Seq::new(129, |_: int| b'a'),
{
    let accepted = recovery_operation_valid(ceiling);
    let too_long = recovery_operation_valid(over);
    let empty = recovery_operation_valid(&[]);
    let malformed = recovery_operation_valid(&[b'a', b'/']);
    assert(accepted && !too_long && !empty && !malformed); // checks recovery_operation_result with agent_worktree_recovery_client::check_recovery_operation in agent_worktree_recovery::recovery_spellings_are_exact
}

pub fn check_recovery_numbered_failure() {
    proof { reveal_strlit("agent_runtime_rejected"); reveal_strlit("other"); }
    let exact = recovery_numbered_failure("agent_runtime_rejected", b"agent_worktree_checkout_retained: ");
    let foreign = recovery_numbered_failure("other", b"agent_worktree_checkout_retained: ");
    let truncated = recovery_numbered_failure("agent_runtime_rejected", b"agent_worktree_checkout_retained:");
    assert(exact && !foreign && !truncated); // checks recovery_numbered_failure_result with agent_worktree_recovery_client::check_recovery_numbered_failure in agent_worktree_recovery::recovery_spellings_are_exact
}

pub fn check_recovery_indeterminate_failure() {
    proof { reveal_strlit("agent_runtime_rejected"); reveal_strlit("other"); }
    let original = recovery_indeterminate_failure("agent_runtime_rejected", b"runtime_mutation_outcome_unknown: ");
    let numbered = recovery_indeterminate_failure("agent_runtime_rejected", b"agent_worktree_checkout_retained: ");
    let truncated = recovery_indeterminate_failure("agent_runtime_rejected", b"runtime_mutation_outcome_unknown:");
    let foreign = recovery_indeterminate_failure("other", b"runtime_mutation_outcome_unknown: ");
    assert(original && numbered && !truncated && !foreign); // checks recovery_indeterminate_failure_result with agent_worktree_recovery_client::check_recovery_indeterminate_failure in agent_worktree_recovery::recovery_spellings_are_exact
}

pub fn check_recovery_original() {
    proof { reveal_strlit("agt"); reveal_strlit("wks"); reveal_strlit("sbx"); reveal_strlit("own"); reveal_strlit("other"); reveal_strlit("wt-+01"); reveal_strlit("cma/"); reveal_strlit("cma/wt-+01"); reveal_strlit("base"); reveal_strlit(""); assert("cma/wt-+01"@ =~= "cma/"@ + "wt-+01"@); }
    let agent = RecoveryAgent { id: "agt", workspace: "wks", sandbox: "sbx", owner: "own", revision: 8, log_sequence: 6, next_fence: 5 };
    let original = RecoveryOriginal { workspace: "wks", sandbox: "sbx", owner: "own", agent: Some("agt"), status: WorktreeStatus::Failed, revision: 1, branch: "cma/wt-+01", name: "wt-+01", base: "base" };
    let accepted = recovery_original_valid(agent, original, Some(0), "own");
    let wrong_owner = recovery_original_valid(agent, RecoveryOriginal { owner: "other", ..original }, Some(0), "own");
    let wrong_status = recovery_original_valid(agent, RecoveryOriginal { status: WorktreeStatus::Ready, ..original }, Some(0), "own");
    let missing_time = recovery_original_valid(agent, original, None, "own");
    let missing_requester = recovery_original_valid(agent, original, Some(0), "");
    assert(accepted && !wrong_owner && !wrong_status && !missing_time && !missing_requester); // checks recovery_original_result with agent_worktree_recovery_client::check_recovery_original in agent_worktree_recovery::recovery_rows_keep_actual_identity_and_counters
}

pub fn check_recovery_counters() {
    proof { reveal_strlit("old"); reveal_strlit("new"); }
    let agent = RecoveryAgent { id: "a", workspace: "w", sandbox: "s", owner: "o", revision: 8, log_sequence: 6, next_fence: 5 };
    let link = RecoveryLink { operation: "key", original: "old", successor: "new" };
    let last = recovery_counters_valid(agent, 7, 6, 4, link);
    let revision_tie = recovery_counters_valid(agent, 8, 6, 4, link);
    let newer_log = recovery_counters_valid(agent, 7, 7, 4, link);
    let fence_tie = recovery_counters_valid(agent, 7, 6, 5, link);
    let same_worktree = recovery_counters_valid(agent, 7, 6, 4, RecoveryLink { successor: "old", ..link });
    assert(last && !revision_tie && !newer_log && !fence_tie && !same_worktree); // checks recovery_counters_result with agent_worktree_recovery_client::check_recovery_counters in agent_worktree_recovery::recovery_rows_keep_actual_identity_and_counters
}

pub fn check_recovery_workspace(path: &[u8], no_workspace: &[u8], wrong: &[u8])
    requires
        path@ == b"/home/cma/"@ + seq![b'a'] + b"/.worktrees/"@ + b"wt-1"@,
        no_workspace@ == b"/home/cma/"@ + b"/.worktrees/"@ + b"wt-1"@,
        wrong@ == b"/home/cma/"@ + seq![b'a'] + b"/.worktrees/"@ + b"wt-2"@,
{
    let found = recovery_workspace(path, b"/home/cma/", b"wt-1");
    let empty = recovery_workspace(no_workspace, b"/home/cma/", b"wt-1");
    let wrong_name = recovery_workspace(wrong, b"/home/cma/", b"wt-1");
    proof {
        let name = b"wt-1"@;
        assert(wrong@[wrong@.len() - 1] == b'2');
        assert(name[name.len() - 1] == b'1');
        assert(!name.is_suffix_of(wrong@)) by {
            if name.is_suffix_of(wrong@) {
                assert(wrong@[wrong@.len() - 1] == name[name.len() - 1]);
            }
        }
    }
    let wrong_home = recovery_workspace(path, b"/home/other/", b"wt-1");
    assert(found == Some((10usize, 11usize)) && empty is None && wrong_name is None && wrong_home is None); // checks recovery_workspace_result with agent_worktree_recovery_client::check_recovery_workspace in agent_worktree_recovery::recovery_spelling_binds_the_original_receipt
}

pub fn check_recovery_receipt_operation() {
    proof { reveal_strlit("worktree:"); reveal_strlit(":"); reveal_strlit(":add:v1"); reveal_strlit("worktree:a:wt-1:add:v1"); reveal_strlit("worktree:a:wt-2:add:v1"); reveal_strlit("a"); reveal_strlit("wt-1"); assert("worktree:a:wt-1:add:v1"@ =~= "worktree:"@ + "a"@ + ":"@ + "wt-1"@ + ":add:v1"@); }
    let exact = recovery_receipt_operation_matches("worktree:a:wt-1:add:v1", "a", "wt-1");
    let different = recovery_receipt_operation_matches("worktree:a:wt-2:add:v1", "a", "wt-1");
    assert(exact && !different); // checks recovery_receipt_operation_result with agent_worktree_recovery_client::check_recovery_receipt_operation in agent_worktree_recovery::recovery_spelling_binds_the_original_receipt
}

pub fn check_recovery_distinct() {
    proof { reveal_strlit("first"); reveal_strlit("second"); reveal_strlit("old"); reveal_strlit("next"); reveal_strlit("new"); }
    let first = RecoveryLink { operation: "first", original: "old", successor: "next" };
    let second = RecoveryLink { operation: "second", original: "next", successor: "new" };
    let exact = recovery_distinct(first, second);
    let repeat = recovery_distinct(first, RecoveryLink { operation: "first", ..second });
    let repeat_original = recovery_distinct(first, RecoveryLink { original: "old", ..second });
    let recycle = recovery_distinct(first, RecoveryLink { successor: "old", ..second });
    assert(exact && !repeat && !repeat_original && !recycle); // checks recovery_distinct_result with agent_worktree_recovery_client::check_recovery_distinct in agent_worktree_recovery::recovery_links_keep_prefix_predecessor_and_tail
}

pub fn check_recovery_edges() {
    proof { reveal_strlit("old"); reveal_strlit("new"); reveal_strlit("other"); }
    let current = RecoveryLink { operation: "key", original: "old", successor: "new" };
    let head = recovery_edges_valid(0, 2, current, None, "other");
    let tail = recovery_edges_valid(1, 2, current, Some("old"), "new");
    let broken = recovery_edges_valid(1, 2, current, Some("other"), "new");
    let wrong_tail = recovery_edges_valid(1, 2, current, Some("old"), "other");
    let out_of_bounds = recovery_edges_valid(2, 2, current, Some("old"), "new");
    assert(head && tail && !broken && !wrong_tail && !out_of_bounds); // checks recovery_edges_result with agent_worktree_recovery_client::check_recovery_edges in agent_worktree_recovery::recovery_links_keep_prefix_predecessor_and_tail
}

pub fn check_recovery_prefix() {
    let compare = |value: &u64| -> (valid: bool) ensures valid <==> *value <= 2 { *value <= 2 };
    let exact: &[u64] = &[1, 2];
    let invalid: &[u64] = &[1, 3, 2];
    let _ = compare(&exact[0]);
    let _ = compare(&exact[1]);
    let _ = compare(&invalid[1]);
    proof {
        assert(recovery_prefix_matches(exact, compare, 2));
        assert(!compare.ensures((&invalid@[1],), true));
        assert(!recovery_prefix_matches(invalid, compare, 3));
    }
    let good = recovery_prefix_valid(exact, compare);
    let bad = recovery_prefix_valid(invalid, compare);
    assert(good && !bad); // checks recovery_prefix_result with agent_worktree_recovery_client::check_recovery_prefix in agent_worktree_recovery::recovery_links_keep_prefix_predecessor_and_tail
}

proof fn recovery_prefix_has_one_answer<'a, T, F: Fn(&'a T) -> bool>(
    prior: &'a [T], compare: F, first: bool, second: bool,
)
    requires recovery_prefix_answers(prior, compare),
        recovery_prefix_result(prior, compare, first),
        recovery_prefix_result(prior, compare, second),
    ensures first == second,
{}

pub fn check_recovery_archive(maximum: &[u64], over: &[u64])
    requires maximum@ == Seq::new(64, |_: int| 7u64), over@ == Seq::new(65, |_: int| 7u64),
{
    proof { reveal_strlit("agent.work.worktree_recoveries"); }
    let validate = |_: usize, _: &u64| -> (valid: bool) ensures valid { true };
    let refuse = |index: usize, value: &u64| -> (valid: bool)
        ensures valid <==> index == 0 && *value == 7
    { index == 0 && *value == 7 };
    let never = |_: usize, _: &u64| -> (valid: bool) requires false { true };
    let exact: &[u64] = &[7];
    let bad: &[u64] = &[7, 7];
    let valid = validate_recovery_archive(maximum, validate);
    let too_many = validate_recovery_archive(over, never);
    let empty = validate_recovery_archive::<u64, _>(&[], never);
    let _ = refuse(0, &exact[0]);
    let _ = refuse(1, &bad[1]);
    proof {
        assert(recovery_archive_prefix(exact, refuse, 1));
        assert(!refuse.ensures((1usize, &bad@[1]), true));
        assert(!recovery_archive_prefix(bad, refuse, 2));
    }
    let one = validate_recovery_archive(exact, refuse);
    let corrupt = validate_recovery_archive(bad, refuse);
    let error = SandboxModelError::InvalidValue { field: "agent.work.worktree_recoveries" };
    assert(valid is Ok && empty is Ok && one is Ok && too_many == Err(error) && corrupt == Err(error)); // checks recovery_archive_result with agent_worktree_recovery_client::check_recovery_archive in agent_worktree_recovery::recovery_archive_checks_the_limit_before_visiting_actual_rows
}

proof fn recovery_archive_has_one_answer<'a, T, F: Fn(usize, &'a T) -> bool>(
    attempts: &'a [T], validate: F, first: Result<(), SandboxModelError>, second: Result<(), SandboxModelError>,
)
    requires recovery_archive_answers(attempts, validate),
        recovery_archive_result(attempts, validate, first),
        recovery_archive_result(attempts, validate, second),
    ensures first == second,
{
    assert(first is Ok <==> second is Ok);
    if first is Ok {
        assert(first->Ok_0 == ());
        assert(second->Ok_0 == ());
        assert(first == second);
    } else {
        assert(first is Err && second is Err);
        assert(first->Err_0 == second->Err_0);
        assert(first == second);
    }
}

}
