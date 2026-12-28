verus! {

pub open spec fn destructive_choice(sandbox: SandboxStatus) -> AdmissionDecision {
    if sandbox is Active || sandbox is Paused || sandbox is Failed
        || sandbox is Retiring || sandbox is Retired
    {
        AdmissionDecision::Admit
    } else {
        AdmissionDecision::Preempt
    }
}

pub open spec fn turn_choice(sandbox: SandboxStatus, agent: AgentStatus) -> AdmissionDecision {
    if agent is Deleted || agent is Deleting {
        AdmissionDecision::Gone410
    } else if sandbox is Failed || agent is Stopping || agent is Stopped || agent is Restarting || agent is Failed {
        AdmissionDecision::Conflict409
    } else {
        AdmissionDecision::Admit
    }
}

pub open spec fn stop_choice(sandbox: SandboxStatus, agent: AgentStatus) -> AdmissionDecision {
    if agent is Deleted || agent is Deleting {
        AdmissionDecision::Gone410
    } else if agent is Starting && (sandbox is Active || sandbox is Provisioning || sandbox is Reviving) {
        AdmissionDecision::Preempt
    } else if sandbox is Active && (agent is Ready || agent is Working || agent is WaitingApproval) {
        AdmissionDecision::Admit
    } else if sandbox is Active && (agent is Stopping || agent is Stopped) {
        AdmissionDecision::Idempotent
    } else {
        AdmissionDecision::Conflict409
    }
}

pub open spec fn delete_choice(sandbox: SandboxStatus, agent: AgentStatus) -> AdmissionDecision {
    if agent is Deleted || agent is Deleting {
        AdmissionDecision::Idempotent
    } else if agent is Starting || agent is Restarting || (agent is Stopping && sandbox is Paused) {
        AdmissionDecision::Preempt
    } else if agent is Stopping || (sandbox is Active && (agent is Ready || agent is Working || agent is WaitingApproval)) {
        AdmissionDecision::Conflict409
    } else {
        destructive_choice(sandbox)
    }
}

pub open spec fn update_choice(state: AdmissionState<'_>, requested: &str) -> AdmissionDecision {
    if state.sandbox is Paused {
        AdmissionDecision::Admit
    } else if state.sandbox is Active || state.sandbox is Reviving || state.sandbox is Rotating {
        match state.in_flight_update_target {
            Some(pinned) if pinned@ == requested@ => AdmissionDecision::Idempotent,
            None if state.sandbox is Active && !state.has_working_agent => AdmissionDecision::Admit,
            _ => AdmissionDecision::Conflict409,
        }
    } else {
        AdmissionDecision::Conflict409
    }
}

pub open spec fn admission_result(state: AdmissionState<'_>, request: AdmissionRequest<'_>, decision: AdmissionDecision) -> bool {
    use AdmissionDecision::*;
    let sandbox = state.sandbox;
    decision == if sandbox is Retiring || sandbox is Retired {
        if request is Retire || request is DeleteAgent || request is RemoveWorkspace { Idempotent } else { Gone410 }
    } else {
        match request {
            AdmissionRequest::Retire => destructive_choice(sandbox),
            AdmissionRequest::Pause => if sandbox is Paused || sandbox is Pausing {
                Idempotent
            } else if sandbox is Active {
                Admit
            } else {
                Conflict409
            },
            AdmissionRequest::Revive => if sandbox is Active || sandbox is Reviving || sandbox is Rotating {
                Idempotent
            } else if sandbox is Paused {
                Admit
            } else {
                Conflict409
            },
            AdmissionRequest::Update { target_image } => update_choice(state, target_image),
            AdmissionRequest::RemoveWorkspace(workspace) => if workspace is Removed || workspace is Removing {
                Idempotent
            } else if workspace is Preparing {
                Preempt
            } else {
                destructive_choice(sandbox)
            },
            AdmissionRequest::Turn(agent) => turn_choice(sandbox, agent),
            AdmissionRequest::StopAgent(agent) => stop_choice(sandbox, agent),
            AdmissionRequest::DeleteAgent(agent) => delete_choice(sandbox, agent),
            AdmissionRequest::RestartAgent(agent) => if agent is Deleted || agent is Deleting {
                Gone410
            } else if sandbox is Active && agent is Stopped {
                Admit
            } else {
                Conflict409
            },
        }
    }
}

}
