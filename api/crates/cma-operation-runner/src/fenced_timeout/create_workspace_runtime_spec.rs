verus! {

pub open spec fn workspace_bootstrap_eligible(policy: WorkspaceParentPolicy<'_>, usage: BootstrapUse) -> bool {
    exists|admitted: bool| cma_sandbox_domain::workspace_bootstrap::workspace_bootstrap_rule(policy.parent, policy.child, policy.runtime, usage, admitted) && admitted
}

pub open spec fn workspace_parent_retired(policy: WorkspaceParentPolicy<'_>) -> bool {
    policy.child.status is Preparing && policy.parent.owner@ == policy.child.owner@
        && (policy.parent.status is Retiring || policy.parent.status is Retired)
        && !policy.capturing && !policy.archive_pending
}

pub open spec fn workspace_runtime_inspection_result(policy: WorkspaceParentPolicy<'_>, action: WorkspaceRuntimeInspection) -> bool {
    let inspect = policy.parent.owner@ == policy.child.owner@ && !policy.capturing && policy.parent.credential_delivered
        && (policy.parent.status is Active || workspace_bootstrap_eligible(policy, BootstrapUse::Inspect));
    let retired = workspace_parent_retired(policy);
    &&& (action is ParentRetired <==> retired)
    &&& (action is Inspect <==> !retired && inspect)
    &&& (action is NotReady <==> !retired && !inspect)
}

pub open spec fn workspace_effect_parent_status_result(policy: WorkspaceParentPolicy<'_>, status: Option<SandboxStatus>) -> bool {
    let allowed = policy.parent.credential_delivered && !policy.capturing && !policy.archive_pending
        && (policy.parent.status is Active || workspace_bootstrap_eligible(policy, BootstrapUse::Prepare));
    (status == Some(policy.parent.status) <==> allowed) && (status is None <==> !allowed)
}

pub open spec fn workspace_mutation_policy_eligible(policy: WorkspaceParentPolicy<'_>) -> bool {
    (policy.parent.sandbox_id@, policy.parent.owner@) == (policy.child.sandbox_id@, policy.child.owner@)
        && policy.parent.credential_delivered && !policy.capturing && !policy.archive_pending
        && (policy.parent.status is Active || workspace_bootstrap_eligible(policy, BootstrapUse::Prepare))
}

pub open spec fn workspace_mutation_target_result<H>(
    policy: WorkspaceParentPolicy<'_>, home: Option<H>, originating_fence: u64, target: WorkspaceMutationTarget<'_,H>,
) -> bool {
    let eligible = workspace_mutation_policy_eligible(policy);
    let retained_home = policy.runtime.home matches Some((received, released)) && received && !released;
    let ready = policy.runtime.binding matches Some((Some(generation), Some(boot)))
        && generation > 0 && generation == policy.runtime.high_water && boot@.len() > 0 && home is Some
        && retained_home;
    &&& (target is Conflict <==> !eligible)
    &&& (target is NotReady <==> eligible && !ready)
    &&& (target is Target <==> eligible && ready)
    &&& (target matches WorkspaceMutationTarget::Target { sandbox, generation, boot, home: attached, originating_fence: origin } ==> {
        &&& sandbox@ == policy.parent.sandbox_id@
        &&& policy.runtime.binding matches Some((Some(bound),Some(bound_boot))) && bound == generation && bound_boot@ == boot@
        &&& home == Some(attached)
        &&& origin == originating_fence
    })
}

pub open spec fn workspace_effect_deadline_result(lease: &ActiveOpLease, deadline: Option<u64>) -> bool {
    let fields = cma_sandbox_domain::lease::lease_facts(lease);
    let eligible = fields.7 is Executing && fields.6 >= 0;
    &&& (deadline is Some <==> eligible)
    &&& (deadline matches Some(value) ==> value as int == fields.6 as int)
}

}
