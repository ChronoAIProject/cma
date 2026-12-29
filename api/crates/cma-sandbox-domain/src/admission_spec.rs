verus! {

// Retirement seals the Sandbox and its descendants. Destructive requests reuse
// that result, and requests for further activity see the sealed authority.
pub open spec fn retires_resources(request: AdmissionRequest<'_>) -> bool {
    request is Retire || request is DeleteAgent || request is RemoveWorkspace
}

pub open spec fn retiring(sandbox: SandboxStatus) -> bool {
    sandbox is Retiring || sandbox is Retired
}

pub open spec fn destructive_preemption(sandbox: SandboxStatus) -> bool {
    sandbox is Provisioning || sandbox is Pausing || sandbox is Reviving || sandbox is Rotating
}

pub open spec fn destructive_choice(sandbox: SandboxStatus) -> AdmissionDecision {
    if destructive_preemption(sandbox) {
        AdmissionDecision::Preempt
    } else {
        AdmissionDecision::Admit
    }
}

pub open spec fn deleted_agent(agent: AgentStatus) -> bool {
    agent is Deleting || agent is Deleted
}

pub open spec fn executing_agent(agent: AgentStatus) -> bool {
    agent is Ready || agent is Working || agent is WaitingApproval
}

pub open spec fn gone(state: AdmissionState<'_>, request: AdmissionRequest<'_>) -> bool {
    if retiring(state.sandbox) {
        !retires_resources(request)
    } else {
        match request {
            AdmissionRequest::Turn(agent) | AdmissionRequest::StopAgent(agent)
                | AdmissionRequest::RestartAgent(agent) => deleted_agent(agent),
            _ => false,
        }
    }
}

pub open spec fn reuses_operation(state: AdmissionState<'_>, request: AdmissionRequest<'_>) -> bool {
    let sandbox = state.sandbox;
    if retiring(sandbox) {
        retires_resources(request)
    } else {
        match request {
            AdmissionRequest::Pause => sandbox is Pausing || sandbox is Paused,
            AdmissionRequest::Revive => sandbox is Active || sandbox is Reviving || sandbox is Rotating,
            AdmissionRequest::Update { target_image } =>
                (sandbox is Active || sandbox is Reviving || sandbox is Rotating)
                    && match state.in_flight_update_target {
                        Some(pinned) => pinned@ == target_image@,
                        None => false,
                    },
            AdmissionRequest::StopAgent(agent) =>
                sandbox is Active && (agent is Stopping || agent is Stopped),
            AdmissionRequest::DeleteAgent(agent) => deleted_agent(agent),
            AdmissionRequest::RemoveWorkspace(workspace) => workspace is Removing || workspace is Removed,
            _ => false,
        }
    }
}

pub open spec fn supersedes_operation(state: AdmissionState<'_>, request: AdmissionRequest<'_>) -> bool {
    let sandbox = state.sandbox;
    !retiring(sandbox) && match request {
        AdmissionRequest::Retire => destructive_choice(sandbox) is Preempt,
        AdmissionRequest::DeleteAgent(agent) =>
            agent is Starting || agent is Restarting
                || (agent is Stopping && sandbox is Paused)
                || (destructive_preemption(sandbox) && !deleted_agent(agent) && !(agent is Stopping)),
        AdmissionRequest::RemoveWorkspace(workspace) =>
            workspace is Preparing || (destructive_preemption(sandbox) && (workspace is Ready || workspace is Failed)),
        AdmissionRequest::StopAgent(agent) =>
            agent is Starting && (sandbox is Active || sandbox is Provisioning || sandbox is Reviving),
        _ => false,
    }
}

pub open spec fn starts_operation(state: AdmissionState<'_>, request: AdmissionRequest<'_>) -> bool {
    let sandbox = state.sandbox;
    !retiring(sandbox) && match request {
        AdmissionRequest::Turn(agent) => !(sandbox is Failed) && (executing_agent(agent) || agent is Starting || agent is Paused),
        AdmissionRequest::StopAgent(agent) => sandbox is Active && executing_agent(agent),
        AdmissionRequest::RestartAgent(agent) => sandbox is Active && agent is Stopped,
        AdmissionRequest::DeleteAgent(agent) =>
            !destructive_preemption(sandbox)
                && (agent is Paused || agent is Stopped || agent is Failed
                    || (!(sandbox is Active) && executing_agent(agent))),
        AdmissionRequest::RemoveWorkspace(workspace) =>
            !destructive_preemption(sandbox) && (workspace is Ready || workspace is Failed),
        AdmissionRequest::Retire => destructive_choice(sandbox) is Admit,
        AdmissionRequest::Pause => sandbox is Active,
        AdmissionRequest::Revive => sandbox is Paused,
        AdmissionRequest::Update { .. } =>
            sandbox is Paused || (sandbox is Active && state.in_flight_update_target is None && !state.has_working_agent),
    }
}

pub open spec fn admission_result(state: AdmissionState<'_>, request: AdmissionRequest<'_>, decision: AdmissionDecision) -> bool {
    match decision {
        AdmissionDecision::Gone410 => gone(state, request),
        AdmissionDecision::Idempotent => reuses_operation(state, request),
        AdmissionDecision::Preempt => supersedes_operation(state, request),
        AdmissionDecision::Admit => starts_operation(state, request),
        AdmissionDecision::Conflict409 => !(gone(state, request) || reuses_operation(state, request)
            || supersedes_operation(state, request) || starts_operation(state, request)),
    }
}

}
