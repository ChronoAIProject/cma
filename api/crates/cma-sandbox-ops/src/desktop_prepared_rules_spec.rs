verus! {

pub open spec fn desktop_preparation_route_rule(
    already_ready: bool, desktop: bool, result: DesktopPreparationRoute,
) -> bool {
    &&& (already_ready <==> result is Complete || result is ReportPair)
    &&& (desktop <==> result is ReportPair || result is ReportAndWait)
}

pub open spec fn desktop_parent_rule(
    workspace: Option<&str>, sandbox: Option<&str>, result: ContextualParent<'_>,
) -> bool {
    match result {
        ContextualParent::Workspace(id) => workspace.is_some() && workspace.unwrap()@ == id@,
        ContextualParent::Sandbox(id) => workspace.is_none() && sandbox.is_some() && sandbox.unwrap()@ == id@,
        ContextualParent::NoParent => workspace.is_none() && sandbox.is_none(),
        ContextualParent::Forbidden => false,
    }
}

pub open spec fn desktop_pool_rule(
    workspace: Option<&str>, sandbox: Option<&str>, machine: bool, result: LifecyclePool,
) -> bool {
    match result {
        LifecyclePool::Existing => workspace.is_some() || sandbox.is_some(),
        LifecyclePool::Machine => workspace.is_none() && sandbox.is_none() && machine,
        LifecyclePool::Agent => workspace.is_none() && sandbox.is_none() && !machine,
    }
}

pub open spec fn desktop_probe_image_rule(
    probe: DesktopProbe, workspace: Option<&str>, sandbox: Option<&str>, result: DesktopImageChoice,
) -> bool {
    match result {
        DesktopImageChoice::Unavailable => probe is TemporarilyUnavailable,
        DesktopImageChoice::Unsupported => probe is Unsupported,
        DesktopImageChoice::RetainedImage => probe is Available && (workspace.is_some() || sandbox.is_some()),
        DesktopImageChoice::CapabilityImage => probe is Available && workspace.is_none() && sandbox.is_none(),
    }
}

pub open spec fn desktop_agent_ready_rule(status: AgentStatus, result: bool) -> bool {
    result <==> (cma_sandbox_domain::status::agent_live(status, true) && !(status is Starting))
}

pub open spec fn desktop_image_admission_rule<T>(
    requested: bool, resolved: T, result: DesktopImageAdmission<T>,
) -> bool {
    match result {
        DesktopImageAdmission::Keep(original) => !requested && original == resolved,
        DesktopImageAdmission::Inspect(original) => requested && original == resolved,
    }
}

}
