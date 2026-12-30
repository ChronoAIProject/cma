//! Preserve readiness and refusal precedence for retained binding hierarchies.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("readiness_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures readiness_lookup_rule(ready, existing_agent, profile_environment, result)))]
pub fn needs_readiness(ready: bool, existing_agent: bool, profile_environment: bool) -> bool {
    ready && !existing_agent && profile_environment
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ReadinessScope<'a> {
    pub sandbox: &'a str,
    pub workspace: &'a str,
    pub owner: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SandboxEvidence<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub removing: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct WorkspaceEvidence<'a> {
    pub id: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub removing: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Readiness {
    Ready,
    Unavailable,
    Corrupt(&'static str),
}

/// Absence means unavailable. Present resources must agree before lifecycle is checked.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_readiness_rule(scope, sandbox, workspace, result)))]
pub fn retained_readiness(
    scope: ReadinessScope<'_>,
    sandbox: Option<SandboxEvidence<'_>>,
    workspace: Option<WorkspaceEvidence<'_>>,
) -> Readiness {
    let (Some(sandbox), Some(workspace)) = (sandbox, workspace) else {
        return Readiness::Unavailable;
    };
    if sandbox.id != scope.sandbox
        || sandbox.owner != scope.owner
        || workspace.id != scope.workspace
        || workspace.owner != scope.owner
        || workspace.sandbox != scope.sandbox
    {
        return Readiness::Corrupt("binding backing resource ownership is inconsistent");
    }
    if sandbox.removing || workspace.removing {
        Readiness::Unavailable
    } else {
        Readiness::Ready
    }
}
