verus! {

pub open spec fn prewrite_rollback_rule<S, A>(
    status: AgentStatus,
    active: Option<u64>,
    turn: u64,
    captured: Rollback<S, A>,
    result: RollbackPlan<S, A>,
) -> bool {
    let working = status is Working;
    let current = active == Some(turn);
    let can_restore = current && (working || status is WaitingApproval);
    match captured {
        Rollback::Settings(settings) => match result { RollbackPlan::RestoreSettings(original) => original == settings, _ => false },
        Rollback::NewTurn => if current && working { result is ClearTurn } else { result is Keep },
        Rollback::Approval(snapshot) => if can_restore {
            match result {
                RollbackPlan::NotifyApproval { snapshot: original, change_status } =>
                    original == snapshot && change_status == working,
                _ => false,
            }
        } else { result is Keep },
        Rollback::WaitingApproval => if current && working { result is WaitForApproval } else { result is Keep },
        Rollback::Unchanged => result is Keep,
    }
}

}
