use super::common::WorkspaceProfileRef;
use super::rules::{
    sandbox_capacity_refusal, valid_runtime_image, SandboxBounds, SandboxCapacity,
    SandboxCapacityRefusal,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("sandbox_admission_checks_spec.rs");

/// Detect an unpublished revision on the actual ordered profile references.
#[cfg_attr(verus_keep_ghost, verus_spec(missing => ensures profile_unpublished_reference_rule(profiles@, missing)))]
pub fn profile_has_unpublished_reference(profiles: &[WorkspaceProfileRef]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= profiles.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] profiles@[i]).revision > 0,
        decreases profiles.len() - index,
    ))]
    while index < profiles.len() {
        if profiles[index].revision == 0 {
            return true;
        }
        index += 1;
    }
    false
}

/// Apply resource shape checks in their historical order using the real image and references.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures sandbox_profile_header_rule(
    bounds, cpu_millis, memory_mib, image, max_workspaces, max_agents, profiles@, refusal
)))]
pub fn sandbox_profile_header_refusal(
    bounds: SandboxBounds,
    cpu_millis: u32,
    memory_mib: u32,
    image: Option<&str>,
    max_workspaces: u8,
    max_agents: u8,
    profiles: &[WorkspaceProfileRef],
) -> Option<SandboxCapacityRefusal> {
    let image_valid = match image {
        Some(image) => valid_runtime_image(image),
        None => true,
    };
    let capacity = SandboxCapacity {
        cpu_millis,
        memory_mib,
        image_valid,
        max_workspaces,
        max_agents,
        workspace_profiles: profiles.len(),
        has_unpublished_reference: profile_has_unpublished_reference(profiles),
    };
    sandbox_capacity_refusal(bounds, capacity)
}

/// Limit the number of declarations before validating any one of them.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures profile_environment_count_rule(variables@, allowed)))]
pub fn profile_environment_count_allowed(
    variables: &[super::sandbox::EnvironmentVariable],
) -> bool {
    variables.len() <= 64
}

/// Require distinct exact declared names after their individual validation.
#[cfg_attr(verus_keep_ghost, verus_spec(unique => ensures profile_environment_uniqueness_rule(variables@, unique)))]
pub fn unique_profile_environment_names(variables: &[super::sandbox::EnvironmentVariable]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= variables.len(),
            forall|i: int, j: int| #![trigger variables@[i], variables@[j]]
                0 <= i < j < index ==> variables@[i].name@ != variables@[j].name@,
        decreases variables.len() - index,
    ))]
    while index < variables.len() {
        let current = variables[index].name.as_str();
        let mut earlier = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                earlier <= index < variables.len(),
                current@ == variables@[index as int].name@,
                forall|i: int| 0 <= i < earlier ==> (#[trigger] variables@[i]).name@ != current@,
            decreases index - earlier,
        ))]
        while earlier < index {
            if variables[earlier].name.as_str() == current {
                return false;
            }
            earlier += 1;
        }
        index += 1;
    }
    true
}
