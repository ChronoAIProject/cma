//! Initial lifecycle preparation, profile identity and desktop selection.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_provision_rules_spec.rs");

// Rule — A live Agent has finished initial preparation only after leaving Starting.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_ready_agent_rule(live, starting, result)))]
pub fn lifecycle_ready_agent(live: bool, starting: bool) -> bool {
    live && !starting
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecyclePool {
    Existing,
    Agent,
    Machine,
}

// Rule — Retained parent creation never selects a fresh pool. New requests use their admitted machine or Agent lane.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_pool_rule(parent, machine, result)))]
pub fn lifecycle_pool(parent: bool, machine: bool) -> LifecyclePool {
    if parent {
        LifecyclePool::Existing
    } else if machine {
        LifecyclePool::Machine
    } else {
        LifecyclePool::Agent
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopImageChoice {
    Unavailable,
    Unsupported,
    CapabilityImage,
    RetainedImage,
}

// Rule — An unavailable desktop probe takes refusal precedence; an admitted existing parent retains its image, and only a new Sandbox selects the verified capability image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_desktop_image_rule(available, temporary, parent, result)))]
pub fn lifecycle_desktop_image(
    available: bool,
    temporary: bool,
    parent: bool,
) -> DesktopImageChoice {
    if !available {
        if temporary {
            DesktopImageChoice::Unavailable
        } else {
            DesktopImageChoice::Unsupported
        }
    } else if parent {
        DesktopImageChoice::RetainedImage
    } else {
        DesktopImageChoice::CapabilityImage
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CanaryProfiles<'a> {
    pub agent: (&'a str, u32),
    pub workspace: (&'a str, u32),
    pub sandbox: (&'a str, u32),
}

// Rule — Every canary profile must retain the exact originally admitted identifier and revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_canary_profiles_rule(observed, admitted, result)))]
pub fn lifecycle_canary_profiles(observed: CanaryProfiles<'_>, admitted: CanaryProfiles<'_>) -> bool {
    observed.agent.0 == admitted.agent.0
        && observed.agent.1 == admitted.agent.1
        && observed.workspace.0 == admitted.workspace.0
        && observed.workspace.1 == admitted.workspace.1
        && observed.sandbox.0 == admitted.sandbox.0
        && observed.sandbox.1 == admitted.sandbox.1
}

// Rule — Early bootstrap is available for repository-profile behavior only before native preparation has already been consumed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_early_bootstrap_rule(repository_profile, native_consumed, result)))]
pub fn lifecycle_early_bootstrap(repository_profile: bool, native_consumed: bool) -> bool {
    repository_profile && !native_consumed
}

// Rule — An existing Workspace or Sandbox cannot enlarge its inherited service scope; every requested service must already be granted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_inherited_scope_rule(requested, inherited, result)))]
pub fn lifecycle_inherited_scope(requested: &[&str], inherited: &[&str]) -> bool {
    crate::operation_rules::binding_alias_subset(requested, inherited)
}
