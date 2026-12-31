verus! {

pub closed spec fn worktree_add_evidence_value(evidence: &WorktreeAddFailureEvidence) -> (Seq<char>, Seq<char>, bool) {
    (evidence.operation_id@, evidence.request_sha256@, evidence.action == WorktreeAddAction::Add)
}

pub open spec fn worktree_add_evidence_rule(
    debt: &AgentCleanupDebt, result: Option<WorktreeAddFailureEvidence>,
) -> bool {
    if debt.effect == AgentEffect::AddWorktree {
        &&& result is Some
        &&& worktree_add_evidence_value(&(result->0)) == (debt.operation_id@, debt.request_sha256@, true)
    } else {
        result is None
    }
}

pub open spec fn creation_worktree_rule(
    current: &WorktreeId, recoveries: Seq<AgentWorktreeRecovery>, result: &WorktreeId,
) -> bool {
    result.0@ == if recoveries.len() == 0 {
        current.0@
    } else {
        recoveries[0].original_worktree.id.0@
    }
}

}
