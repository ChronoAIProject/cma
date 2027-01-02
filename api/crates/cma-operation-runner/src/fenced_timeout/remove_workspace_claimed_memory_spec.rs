use crate::removal::child_scope_result;

verus! {

pub open spec fn removal_evidence_read_result(
    roster: MemoryRemovalRoster, mode: RemovalEvidenceMode, result: RemovalEvidenceRead,
) -> bool {
    match result {
        RemovalEvidenceRead::Corrupt => roster is Corrupt,
        RemovalEvidenceRead::Drift => roster is Conflict,
        RemovalEvidenceRead::DeletedAgents => roster is Matched && mode is ValidateDeleted,
        RemovalEvidenceRead::AllVictims => roster is Matched && mode is ConfirmTerminal,
    }
}

pub open spec fn removal_terminal_answer_result<E>(evidence: Result<bool, E>, terminal: bool) -> bool {
    terminal <==> (evidence matches Ok(accepted) && accepted)
}

pub open spec fn removal_roster_member_result(workspace: &str, row_workspace: &str, member: bool) -> bool {
    member <==> workspace@ == row_workspace@
}

pub open spec fn active_removal_child_result(
    workspace: RemovalChildScope<'_>, child: RemovalChildScope<'_>, status: AgentStatus,
    result: ActiveRemovalChildAction,
) -> bool {
    let same_scope = child_scope_result(workspace, child, true);
    let stop = status is Starting || status is Ready || status is Working
        || status is WaitingApproval || status is Paused;
    let delete = status is Stopped || status is Failed;
    match result {
        ActiveRemovalChildAction::Conflict => !same_scope,
        ActiveRemovalChildAction::Stop => same_scope && stop,
        ActiveRemovalChildAction::Delete => same_scope && delete,
        ActiveRemovalChildAction::Skip => same_scope && !stop && !delete,
    }
}

}
