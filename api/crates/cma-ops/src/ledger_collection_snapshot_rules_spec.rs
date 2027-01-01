verus! {

pub open spec fn ledger_collection_read_plan_rule(valid: bool, seconds: Option<u64>) -> bool {
    if valid { seconds == Some(5u64) } else { seconds is None }
}

pub open spec fn ledger_collection_release_rule<T, Error>(
    released: bool,
    observed: Result<T, Error>,
    unavailable: Error,
    result: Result<T, Error>,
) -> bool {
    if released { result == observed } else { result == Err(unavailable) }
}

pub open spec fn ledger_collection_runtime_rule(
    observed: LedgerRuntimeObservation<'_>,
    expected: LedgerRuntimeRequest<'_>,
    agrees: bool,
) -> bool {
    agrees == (
        observed.sandbox@ == expected.sandbox@
        && observed.revision == expected.revision
        && observed.generation == Some(expected.generation)
        && (observed.boot matches Some(boot) && boot@ == expected.boot@)
    )
}

pub open spec fn ledger_collection_home_rule(observed: Option<&str>, expected: &str, agrees: bool) -> bool {
    agrees == (observed matches Some(identity) && identity@ == expected@)
}

pub open spec fn ledger_group_first_read_rule(
    group: LedgerGroupObservation<'_>,
    sandbox: &str,
    read: LedgerGroupRead<'_>,
) -> bool {
    match read {
        LedgerGroupRead::Agent { id, agent_collection, worktree_collection, workspace_collection } => {
            (group matches LedgerGroupObservation::Agent(original) && id@ == original@)
                && agent_collection@ == "agents"@
                && worktree_collection@ == "worktrees"@
                && workspace_collection@ == "workspaces"@
        }
        LedgerGroupRead::Named { sandbox: kept, workspace, worktree } => {
            (group matches LedgerGroupObservation::Named {
                workspace: original_workspace,
                worktree: original_worktree,
            } && workspace@ == original_workspace@ && worktree@ == original_worktree@)
                && kept@ == sandbox@
        }
    }
}

pub open spec fn ledger_collection_parents_rule(workspace_same: bool, worktree_same: bool, agrees: bool) -> bool {
    agrees == (workspace_same && worktree_same)
}

pub open spec fn ledger_collection_dependency_rule<T>(prior_same: Option<bool>, current: T, keep: Option<T>) -> bool {
    if prior_same == Some(false) { keep is None } else { keep == Some(current) }
}

}
