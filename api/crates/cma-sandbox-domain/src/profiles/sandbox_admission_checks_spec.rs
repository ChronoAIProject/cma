use super::rules::{runtime_image_rule, sandbox_capacity_rule};

verus! {

pub open spec fn profile_unpublished_reference_rule(
    profiles: Seq<WorkspaceProfileRef>, missing: bool,
) -> bool {
    missing == (exists|i: int| 0 <= i < profiles.len() && (#[trigger] profiles[i]).revision == 0)
}

pub open spec fn sandbox_profile_header_rule(
    bounds: SandboxBounds, cpu_millis: u32, memory_mib: u32, image: Option<&str>,
    max_workspaces: u8, max_agents: u8, profiles: Seq<WorkspaceProfileRef>,
    refusal: Option<SandboxCapacityRefusal>,
) -> bool {
    sandbox_capacity_rule(bounds, SandboxCapacity {
        cpu_millis,
        memory_mib,
        image_valid: match image {
            Some(image) => runtime_image_rule(vstd::utf8::encode_utf8(image@), true),
            None => true,
        },
        max_workspaces,
        max_agents,
        workspace_profiles: profiles.len() as usize,
        has_unpublished_reference: profile_unpublished_reference_rule(profiles, true),
    }, refusal)
}

pub open spec fn profile_environment_count_rule(
    variables: Seq<super::sandbox::EnvironmentVariable>, allowed: bool,
) -> bool {
    allowed == (variables.len() <= 64)
}

pub open spec fn profile_environment_uniqueness_rule(
    variables: Seq<super::sandbox::EnvironmentVariable>, unique: bool,
) -> bool {
    unique == (forall|i: int, j: int| #![trigger variables[i], variables[j]]
        0 <= i < j < variables.len() ==> variables[i].name@ != variables[j].name@)
}

} // verus!
