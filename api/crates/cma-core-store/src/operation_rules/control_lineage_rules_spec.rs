verus! {

pub open spec fn control_effect_fields_result(fields: [&'static str; 6]) -> bool {
    &&& fields@[0]@ == "startup_open_payload"@
    &&& fields@[1]@ == "startup_open_provenance"@
    &&& fields@[2]@ == "startup_ready_receipt"@
    &&& fields@[3]@ == "startup_purge_reservation"@
    &&& fields@[4]@ == "startup_failure_receipt"@
    &&& fields@[5]@ == "owner_stop_acknowledgement"@
}

pub open spec fn control_lineage_step_result(
    input: &ControlLineage<'_>,
    observed: &ControlLineageProgress,
    step: ControlLineageStep<'_>,
) -> bool {
    let stop = input.incumbent matches Some((kind, id)) && kind is StopAgent && id@ == input.operation@;
    let stop_denied = stop && (observed.stop_permitted matches Some(permitted) && !permitted);
    let authorized = !stop || (observed.stop_permitted matches Some(permitted) && permitted);
    let worktree_valid = input.worktree.revision <= i64::MAX as u64;
    let workspace_valid = input.workspace.revision <= i64::MAX as u64;
    let sandbox_valid = input.sandbox.revision <= i64::MAX as u64;
    let worktree_marked = authorized && worktree_valid && observed.worktree_matches == Some(1u64);
    let workspace_marked = worktree_marked && workspace_valid && observed.workspace_matches == Some(1u64);
    let sandbox_marked = workspace_marked && sandbox_valid && observed.sandbox_matches == Some(1u64);
    let worktree_refused = !worktree_valid || (observed.worktree_matches matches Some(count) && count != 1);
    let workspace_refused = !workspace_valid || (observed.workspace_matches matches Some(count) && count != 1);
    let sandbox_refused = !sandbox_valid || (observed.sandbox_matches matches Some(count) && count != 1);
    match step {
        ControlLineageStep::CheckStopWorkspace { local_claim } =>
            stop && observed.stop_permitted is None && local_claim == input.local_claim,
        ControlLineageStep::Fenced => sandbox_marked,
        ControlLineageStep::Conflict =>
            stop_denied || (authorized && worktree_refused)
                || (worktree_marked && workspace_refused)
                || (workspace_marked && sandbox_refused),
        ControlLineageStep::Mark { filter, owner, revision, operation, advance_sequence } => {
            &&& owner@ == input.owner@
            &&& operation@ == input.operation@
            &&& advance_sequence == 1
            &&& match filter {
                LineageParentFilter::Worktree { id, workspace, sandbox, agent } =>
                    authorized && worktree_valid && observed.worktree_matches is None
                    && revision as int == input.worktree.revision as int && id@ == input.worktree.id@
                    && workspace@ == input.agent_workspace@ && sandbox@ == input.agent_sandbox@
                    && agent@ == input.agent@,
                LineageParentFilter::Workspace { id, sandbox, status, exclude_cleanup } =>
                    worktree_marked && workspace_valid && observed.workspace_matches is None
                    && revision as int == input.workspace.revision as int && id@ == input.workspace.id@
                    && sandbox@ == input.agent_sandbox@ && (status is Some <==> stop)
                    && (status matches Some(observed_status) ==> observed_status == input.workspace_status)
                    && exclude_cleanup == input.excludes_parent_cleanup,
                LineageParentFilter::Sandbox { id, exclude_cleanup } =>
                    workspace_marked && sandbox_valid && observed.sandbox_matches is None
                    && revision as int == input.sandbox.revision as int && id@ == input.sandbox.id@
                    && exclude_cleanup == input.excludes_parent_cleanup,
            }
        }
    }
}

}
