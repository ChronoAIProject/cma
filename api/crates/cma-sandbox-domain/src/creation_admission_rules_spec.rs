use crate::lease::lease_facts;

verus! {

pub open spec fn creation_admission_status_rule(
    status: SandboxStatus, capture_held: bool, retained: Option<&ActiveOpLease>, allowed: bool,
) -> bool {
    allowed == (!capture_held && (status is Active || status is Paused
        || (status is Reviving && retained is Some
            && lease_facts(retained->0).1 is ReviveSandbox && lease_facts(retained->0).7 is Executing)))
}

pub open spec fn creation_admission_plan_rule(
    status: SandboxStatus, capture_held: bool, retained: Option<&ActiveOpLease>,
    cause: SandboxReviveCause, supplied: Option<ActiveOpLease>, revision: u64,
    result: Result<CreationAdmissionPlan, SandboxModelError>,
) -> bool {
    let admitted = creation_admission_status_rule(status, capture_held, retained, true)
        && (cause is WorkspaceCreation || cause is AgentCreation || cause is TriggerLaunch)
        && ((status is Paused) == (supplied is Some));
    match result {
        Ok(CreationAdmissionPlan::Resume) => admitted && status is Reviving,
        Ok(CreationAdmissionPlan::Revive(lease)) => admitted && status is Paused && supplied == Some(lease),
        Ok(CreationAdmissionPlan::Refresh { revision: next }) =>
            admitted && status is Active && next as int == revision as int + 1,
        Err(SandboxModelError::InvalidValue { field }) =>
            (!admitted && field@ == "sandbox.creation_admission"@)
            || (admitted && status is Active && revision == u64::MAX && field@ == "sandbox.revision"@),
        _ => false,
    }
}

pub open spec fn creation_restore_participant_rule(
    home_retained: bool, status: AgentStatus, stop_requested: bool, restore: bool,
) -> bool {
    restore == (home_retained && !stop_requested
        && (status is Ready || status is Working || status is WaitingApproval || status is Paused))
}

} // verus!
