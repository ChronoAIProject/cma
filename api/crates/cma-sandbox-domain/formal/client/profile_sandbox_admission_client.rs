use cma_sandbox_domain::profiles::rules::{SandboxBounds, SandboxCapacityRefusal};
use cma_sandbox_domain::profiles::sandbox_admission_checks::{
    profile_environment_count_allowed, profile_has_unpublished_reference,
    sandbox_profile_header_refusal, unique_profile_environment_names,
};
use cma_sandbox_domain::profiles::{EnvironmentVariable, WorkspaceProfileRef};
use cma_types::WorkspaceProfileId;
use vstd::prelude::*;

verus! {

pub fn check_profile_unpublished_reference(profiles: &[WorkspaceProfileRef]) {
    let missing = profile_has_unpublished_reference(profiles);
    let ghost zero_revision = exists|i: int| 0 <= i < profiles@.len() && (#[trigger] profiles@[i]).revision == 0;
    assert(missing == zero_revision); // checks profile_unpublished_reference_rule with profile_sandbox_admission_client::check_profile_unpublished_reference in profile_snapshot_boundary::sandbox_profile_uses_original_reference_and_environment_rules
}

pub fn check_sandbox_profile_header_refusal(id: WorkspaceProfileId) {
    let published = [WorkspaceProfileRef { id, revision: 0 }];
    let bounds = SandboxBounds {
        min_cpu_millis: 100,
        max_cpu_millis: 200,
        min_memory_mib: 128,
        max_memory_mib: 256,
    };
    let refused = sandbox_profile_header_refusal(bounds, 150, 200, None, 2, 3, &published);
    assert(refused is Some && refused->0 is WorkspaceReference); // checks sandbox_profile_header_rule with profile_sandbox_admission_client::check_sandbox_profile_header_refusal in profile_snapshot_boundary::sandbox_profile_uses_original_reference_and_environment_rules
}

pub fn check_profile_environment_count(variables: &[EnvironmentVariable]) {
    let allowed = profile_environment_count_allowed(variables);
    assert(allowed == (variables.len() <= 64)); // checks profile_environment_count_rule with profile_sandbox_admission_client::check_profile_environment_count in profile_snapshot_boundary::sandbox_profile_uses_original_reference_and_environment_rules
}

pub fn check_profile_environment_uniqueness(name: &String, first: String, next: String) {
    let variables = [
        EnvironmentVariable { name: name.clone(), value: first },
        EnvironmentVariable { name: name.clone(), value: next },
    ];
    let distinct = unique_profile_environment_names(&variables);
    assert(!distinct); // checks profile_environment_uniqueness_rule with profile_sandbox_admission_client::check_profile_environment_uniqueness in profile_snapshot_boundary::sandbox_profile_uses_original_reference_and_environment_rules
}

} // verus!
