use cma_sandbox_ops::lifecycle_resource_refusal_rules::{
    lifecycle_agent_refusal, lifecycle_sandbox_refusal, lifecycle_workspace_refusal,
    LifecycleAgentFailure as Agent, LifecycleResourceRefusal as Public,
    LifecycleSandboxFailure as Sandbox, LifecycleSandboxRefusal as SandboxPublic,
    LifecycleWorkspaceFailure as Workspace,
};
use vstd::prelude::*;

verus! {

pub fn check_lifecycle_sandbox_refusal_rule(usage: u64) {
    let quota = lifecycle_sandbox_refusal(Sandbox::<u8, _>::SandboxLimitReached { limit: 37, live: 41, usage });
    let missing = lifecycle_sandbox_refusal(Sandbox::<_, u64>::NotFound(12u8));
    let invalid = lifecycle_sandbox_refusal(Sandbox::<_, u64>::InvalidServiceAccess(14u8));
    let ghost exact = (match quota {
        SandboxPublic::Limit { limit, live, usage: carried } => limit == 37 && live == 41 && carried == usage,
        _ => false,
    }) && (match missing {
        SandboxPublic::Resource(Public::Conflict(value)) => value == 12,
        _ => false,
    }) && (match invalid {
        SandboxPublic::Resource(Public::Invalid(value)) => value == 14,
        _ => false,
    });
    assert(exact); // checks lifecycle_sandbox_refusal_rule with lifecycle_resource_refusal_client::check_lifecycle_sandbox_refusal_rule in lifecycle_validation::resource_refusals_preserve_quota_and_exact_public_families
}

pub fn check_lifecycle_workspace_refusal_rule() {
    let forbidden = lifecycle_workspace_refusal(Workspace::<u8>::NotFound);
    let conflict = lifecycle_workspace_refusal(Workspace::SandboxNotReady(41u8));
    let removal = lifecycle_workspace_refusal(Workspace::<u8>::RemovalSandboxPaused);
    let invalid = lifecycle_workspace_refusal(Workspace::InvalidProfile(24u8));
    assert(forbidden is Forbidden && conflict == Public::Conflict(41u8) && removal is Unavailable && invalid == Public::Invalid(24u8)); // checks lifecycle_workspace_refusal_rule with lifecycle_resource_refusal_client::check_lifecycle_workspace_refusal_rule in lifecycle_validation::resource_refusals_preserve_quota_and_exact_public_families
}

pub fn check_lifecycle_agent_refusal_rule(detail: String) {
    let ghost text = detail@;
    let invalid = lifecycle_agent_refusal(Agent::<u8>::InvalidRequest(detail));
    let forbidden = lifecycle_agent_refusal(Agent::<u8>::Forbidden);
    let missing = lifecycle_agent_refusal(Agent::<u8>::NotFound);
    let conflict = lifecycle_agent_refusal(Agent::ControlConflict(37u8));
    let ghost exact = (match &invalid { Public::InvalidDetail(actual) => actual@ == text, _ => false })
        && forbidden is Forbidden && missing is Unavailable && conflict == Public::Conflict(37u8);
    assert(exact); // checks lifecycle_agent_refusal_rule with lifecycle_resource_refusal_client::check_lifecycle_agent_refusal_rule in lifecycle_validation::resource_refusals_preserve_quota_and_exact_public_families
}

}
