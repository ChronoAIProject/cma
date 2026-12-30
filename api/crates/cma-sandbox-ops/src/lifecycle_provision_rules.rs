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

// Rule — Every canary profile must retain the exact recorded Agent identity, revision, Workspace profile and Sandbox profile.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_canary_profiles_rule(agent, revision, workspace, sandbox, result)))]
pub fn lifecycle_canary_profiles(
    agent: bool,
    revision: bool,
    workspace: bool,
    sandbox: bool,
) -> bool {
    agent && revision && workspace && sandbox
}

// Rule — Early bootstrap is available for repository-profile behavior only before native preparation has already been consumed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_early_bootstrap_rule(repository_profile, native_consumed, result)))]
pub fn lifecycle_early_bootstrap(repository_profile: bool, native_consumed: bool) -> bool {
    repository_profile && !native_consumed
}

// Rule — An existing Workspace or Sandbox cannot enlarge its inherited service scope; every requested service must already be granted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_inherited_scope_rule(grants, result)))]
pub fn lifecycle_inherited_scope(grants: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= grants.len(),
        forall|j: int| 0 <= j < index ==> grants@[j],
        decreases grants.len() - index,
    ))]
    while index < grants.len() {
        if !grants[index] {
            return false;
        }
        index += 1;
    }
    true
}
