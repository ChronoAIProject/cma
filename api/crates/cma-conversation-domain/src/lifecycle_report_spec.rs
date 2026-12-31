verus! {

pub open spec fn lifecycle_report_rule(
    quiesced: bool, credential: bool, failed: bool, status: bool, report: LifecycleReport,
) -> bool {
    match report {
        LifecycleReport::RecoveryQuiesced => quiesced,
        LifecycleReport::CredentialChanged => credential && !quiesced,
        LifecycleReport::Failed => failed && !(quiesced || credential),
        LifecycleReport::StatusChanged => status && !(quiesced || credential || failed),
        LifecycleReport::Nothing => !(quiesced || credential || failed || status),
    }
}

pub open spec fn publication_event_rule(
    from: SandboxState, operation: LifecycleOperation, phase: OperationPhase, publication: Option<ActivePublication>,
) -> bool {
    let revived = from is Reviving && operation is ReviveSandbox && phase is Executing;
    let rolled_back = from is Pausing && operation is PauseSandbox && phase is FencingRollback;
    let rotated = from is Rotating && operation is UpdateSandboxImage && phase is Executing;
    match publication {
        Some(ActivePublication::Revived) => revived,
        Some(ActivePublication::PauseRolledBack) => rolled_back,
        Some(ActivePublication::Rotated) => rotated,
        None => !revived && !rolled_back && !rotated,
    }
}

pub open spec fn agent_origin_rule(operation: Option<LifecycleOperation>, source: AgentStatusSource) -> bool {
    let logged = operation == Some(LifecycleOperation::PauseSandbox);
    let paused = operation == Some(LifecycleOperation::ReviveSandbox) || operation == Some(LifecycleOperation::UpdateSandboxImage);
    match source {
        AgentStatusSource::Logged => logged,
        AgentStatusSource::Paused => paused,
        AgentStatusSource::Unreported => !logged && !paused,
    }
}

pub open spec fn interruptible_turn_rule(
    sandbox: SandboxState, agent: AgentState, stopping: bool, interruptible: bool,
) -> bool {
    interruptible <==> (agent is Working || agent is WaitingApproval) && sandbox is Active && !stopping
}

}
