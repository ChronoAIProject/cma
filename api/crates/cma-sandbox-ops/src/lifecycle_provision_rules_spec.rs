verus! {
pub open spec fn lifecycle_ready_agent_rule(live: bool, starting: bool, result: bool) -> bool {
    result <==> (live && !starting)
}
pub open spec fn lifecycle_pool_rule(parent: bool, machine: bool, result: LifecyclePool) -> bool {
    match result {
        LifecyclePool::Existing => parent,
        LifecyclePool::Machine => !parent && machine,
        LifecyclePool::Agent => !parent && !machine,
    }
}
pub open spec fn lifecycle_desktop_image_rule(available: bool, temporary: bool, parent: bool, result: DesktopImageChoice) -> bool {
    match result {
        DesktopImageChoice::Unavailable => !available && temporary,
        DesktopImageChoice::Unsupported => !available && !temporary,
        DesktopImageChoice::CapabilityImage => available && !parent,
        DesktopImageChoice::RetainedImage => available && parent,
    }
}
pub open spec fn lifecycle_canary_profiles_rule(agent: bool, revision: bool, workspace: bool, sandbox: bool, result: bool) -> bool {
    result <==> (agent && revision && workspace && sandbox)
}
pub open spec fn lifecycle_early_bootstrap_rule(repository_profile: bool, native_consumed: bool, result: bool) -> bool {
    result <==> (repository_profile && !native_consumed)
}
pub open spec fn lifecycle_inherited_scope_rule(grants: &[bool], result: bool) -> bool {
    result <==> (forall|j: int| 0 <= j < grants@.len() ==> grants@[j])
}
}
