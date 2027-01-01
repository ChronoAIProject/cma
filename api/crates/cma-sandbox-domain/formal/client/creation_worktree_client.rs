use cma_sandbox_domain::agent_work::{AgentCleanupDebt, AgentEffect};
use cma_sandbox_domain::worktree_recovery_records::{
    creation_worktree_from_recoveries, retained_worktree_add_evidence, worktree_add_evidence_value,
    AgentWorktreeRecovery,
};
use cma_types::WorktreeId;
use vstd::prelude::*;

verus! {

pub fn check_worktree_add_evidence() {
    let original = AgentCleanupDebt {
        effect: AgentEffect::OpenConversation,
        operation_id: "add-original".to_owned(),
        request_sha256: "recorded-digest".to_owned(),
    };
    let refused = retained_worktree_add_evidence(&original);
    assert(refused is None); // checks worktree_add_evidence_rule with creation_worktree_client::check_worktree_add_evidence in worktree::worktree_add_evidence_requires_the_original_effect
    let debt = AgentCleanupDebt { effect: AgentEffect::AddWorktree, ..original };
    let accepted = retained_worktree_add_evidence(&debt);
    assert(accepted is Some && worktree_add_evidence_value(&(accepted->0)) == ("add-original"@, "recorded-digest"@, true));
}

pub fn check_creation_worktree(
    mut earliest: AgentWorktreeRecovery,
    mut later: AgentWorktreeRecovery,
) {
    let current = WorktreeId("current".to_owned());
    let absent: &[AgentWorktreeRecovery] = &[];
    let initial = creation_worktree_from_recoveries(&current, absent);
    assert(initial.0@ == "current"@);

    earliest.original_worktree.id = WorktreeId("first".to_owned());
    later.original_worktree.id = WorktreeId("later".to_owned());
    let attempts = vec![earliest, later];
    let original = creation_worktree_from_recoveries(&current, &attempts);
    assert(original.0@ == "first"@); // checks creation_worktree_rule with creation_worktree_client::check_creation_worktree in worktree::creation_worktree_keeps_the_first_retained_original
}

}
