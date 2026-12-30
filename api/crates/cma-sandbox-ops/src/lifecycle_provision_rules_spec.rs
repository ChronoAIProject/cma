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
pub open spec fn lifecycle_canary_profiles_rule(observed: CanaryProfiles, admitted: CanaryProfiles, result: bool) -> bool {
    result <==> (observed.agent.0@ == admitted.agent.0@ && observed.agent.1 == admitted.agent.1
        && observed.workspace.0@ == admitted.workspace.0@ && observed.workspace.1 == admitted.workspace.1
        && observed.sandbox.0@ == admitted.sandbox.0@ && observed.sandbox.1 == admitted.sandbox.1)
}
pub open spec fn lifecycle_early_bootstrap_rule(repository_profile: bool, native_consumed: bool, result: bool) -> bool {
    result <==> (repository_profile && !native_consumed)
}
pub open spec fn lifecycle_inherited_scope_rule(requested: &[&str], inherited: &[&str], result: bool) -> bool {
    result <==> (forall|i: int| 0 <= i < requested@.len() ==>
        crate::operation_rules::binding_alias_contains(inherited@, #[trigger] requested@[i]))
}
}
