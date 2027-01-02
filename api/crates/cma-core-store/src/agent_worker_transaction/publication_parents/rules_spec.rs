verus! {

pub open spec fn refused_startup_rule(step: &RefusedStartup, refuses: bool) -> bool {
    refuses <==> {
        &&& step.current is Starting && step.next is Failed && step.starts && step.debts == 0
        &&& step.logged matches Some(logged) && step.kept matches Some(kept) && {
            &&& logged.class@ == "agent_lineage_invalid"@
            &&& kept.class@ == logged.class@ && kept.detail@ == logged.detail@
        }
    }
}

pub open spec fn publication_owner_rule(lineage: JudgedLineage, refuses: bool, owner: Option<WorkspaceOwner>) -> bool {
    match owner {
        None => lineage is Rejected && !refuses,
        Some(WorkspaceOwner::Foreign) => refuses && lineage == (JudgedLineage::Rejected { workspace_foreign: true }),
        Some(WorkspaceOwner::Own) => lineage is Authorized
            || (refuses && lineage == (JudgedLineage::Rejected { workspace_foreign: false })),
    }
}

pub open spec fn rebuilt_publication_rule(step: &RebuiltStep, rebuilt: bool) -> bool {
    rebuilt <==> step.lineage is Authorized && {
        ||| step.base_commit@ == ""@ && step.untouched && (step.binds || step.waits)
        ||| step.current is Restarting && step.next is Ready && step.restarts
    }
}

pub open spec fn newer_parent_rule(rebuilt: bool, found: bool, newer: bool) -> bool {
    newer <==> rebuilt && found
}

pub open spec fn observed_open_parents_rule(sandbox: bool, workspace: bool, worktree: bool, same: bool) -> bool {
    same <==> sandbox && workspace && worktree
}

pub open spec fn settled_startup_lease_rule(outcome: TransitionOutcome, settled: bool) -> bool {
    settled <==> outcome is Applied
}

}
