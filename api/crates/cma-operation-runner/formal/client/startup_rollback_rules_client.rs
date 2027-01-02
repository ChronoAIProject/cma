use cma_operation_runner::fenced_timeout::startup_rollback_rules::*;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

pub fn check_startup_checkout_refusal(expected: Option<&str>, effect: &str, digest: &[u8], detail: &str) {
    proof { reveal_strlit("checkout"); }
    let digest_example = &[b'A'; 64];
    let accepted = startup_checkout_refusal_matches(Some("open"), "open", digest_example, "checkout");
    let missing = startup_checkout_refusal_matches(None, "open", digest_example, "checkout");
    assert(!missing); // checks startup_checkout_refusal_result with check_startup_checkout_refusal in startup_rollback_rules::checkout_receipt_keeps_the_key_and_digest_format
    assert(accepted);
    let compared = startup_checkout_refusal_matches(expected, effect, digest, detail);
    assert(compared ==> expected is Some && expected->Some_0@ == effect@ && digest@.len() == 64 && detail@.len() > 0);
}

pub fn check_startup_checkout_lease(start_agent: bool, fencing_rollback: bool) {
    let old_phase = startup_checkout_lease_allowed(true, false);
    let rollback = startup_checkout_lease_allowed(true, true);
    assert(!old_phase); // checks startup_checkout_lease_result with check_startup_checkout_lease in startup_rollback_rules::checkout_receipt_requires_a_startup_rollback_fence
    assert(rollback);
    let actual = startup_checkout_lease_allowed(start_agent, fencing_rollback);
    assert(actual <==> start_agent && fencing_rollback);
}

pub fn check_startup_worktree_rollback(
    kind: MajorOpKind, phase: OpExecPhase, expected: &str, effect: &str, digest: &[u8], detail: &str,
) {
    let accepted = startup_worktree_rollback_matches(kind, phase, expected, effect, digest, detail);
    proof { reveal_strlit("modified checkout"); reveal_strlit("open"); reveal_strlit("other"); }
    let sample = &[b'a'; 64];
    let executing = startup_worktree_rollback_matches(MajorOpKind::StartAgent, OpExecPhase::Executing, "open", "open", sample, "modified checkout");
    assert(!executing); // checks startup_worktree_rollback_result with check_startup_worktree_rollback in startup_rollback_rules::startup_rollback_refuses_foreign_or_incomplete_checkout_evidence
    assert(accepted ==> kind is StartAgent && phase is FencingRollback && expected@ == effect@);
    let exact = startup_worktree_rollback_matches(MajorOpKind::StartAgent, OpExecPhase::FencingRollback, "open", "open", sample, "modified checkout");
    let foreign = startup_worktree_rollback_matches(MajorOpKind::StartAgent, OpExecPhase::FencingRollback, "open", "other", sample, "modified checkout");
    assert(exact && !foreign);
}

}
