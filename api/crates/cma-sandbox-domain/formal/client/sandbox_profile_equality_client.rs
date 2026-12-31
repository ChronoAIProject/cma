use cma_sandbox_contract::provider_selection::AgentProvider;
use cma_sandbox_domain::profiles::{
    same_sandbox_profile, same_sandbox_profile_snapshot, ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
};
use cma_types::SandboxProfileId;
use vstd::prelude::*;

verus! {

pub fn check_sandbox_profile_equality(left: &SandboxProfileContent, right: &SandboxProfileContent) {
    let equal = same_sandbox_profile(left, right);
    assert(equal ==> left.memory_mib == right.memory_mib); // checks sandbox_profile_equality_rule with sandbox_profile_equality_client::check_sandbox_profile_equality in binding_sandbox_profile_equality::sandbox_profile_comparison_includes_capacity_and_retained_order
    assert(equal ==> left.cpu_millis == right.cpu_millis && left.agent_provider == right.agent_provider
        && left.model_access == right.model_access && left.service_scopes@.len() == right.service_scopes@.len()
        && left.environment_variables@.len() == right.environment_variables@.len());
    let first = SandboxProfileContent {
        cpu_millis: 1000, memory_mib: 2048, runtime_image: None, service_scopes: Vec::new(),
        agent_provider: AgentProvider::Codex, model_access: ModelAccess::ChronoaiManaged,
        max_workspaces: 4, max_agents_per_workspace: 8, workspace_profiles: Vec::new(),
        software_install_commands: Vec::new(), environment_variables: Vec::new(),
    };
    let changed = SandboxProfileContent {
        cpu_millis: 1000, memory_mib: 4096, runtime_image: None, service_scopes: Vec::new(),
        agent_provider: AgentProvider::Codex, model_access: ModelAccess::ChronoaiManaged,
        max_workspaces: 4, max_agents_per_workspace: 8, workspace_profiles: Vec::new(),
        software_install_commands: Vec::new(), environment_variables: Vec::new(),
    };
    let replay = same_sandbox_profile(&first, &first);
    let differs = same_sandbox_profile(&first, &changed);
    assert(replay && !differs);
}

pub fn check_sandbox_profile_snapshot_equality(left: &SandboxProfileSnapshot, right: &SandboxProfileSnapshot) {
    let equal = same_sandbox_profile_snapshot(left, right);
    assert(equal ==> left.always_on == right.always_on); // checks sandbox_profile_snapshot_equality_rule with sandbox_profile_equality_client::check_sandbox_profile_snapshot_equality in binding_sandbox_profile_equality::sandbox_snapshot_keeps_original_availability_and_profile
    assert(equal ==> left.id.0@ == right.id.0@ && left.revision == right.revision
        && left.digest@ == right.digest@ && left.content.max_workspaces == right.content.max_workspaces);

    let current = SandboxProfileSnapshot {
        id: SandboxProfileId("profile".to_owned()), revision: 7, digest: "original".to_owned(),
        always_on: None, content: SandboxProfileContent {
            cpu_millis: 1000, memory_mib: 2048, runtime_image: None, service_scopes: Vec::new(),
            agent_provider: AgentProvider::Codex, model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 4, max_agents_per_workspace: 8, workspace_profiles: Vec::new(),
            software_install_commands: Vec::new(), environment_variables: Vec::new(),
        },
    };
    let updated = SandboxProfileSnapshot {
        id: SandboxProfileId("profile".to_owned()), revision: 7, digest: "original".to_owned(),
        always_on: Some(false), content: SandboxProfileContent {
            cpu_millis: 1000, memory_mib: 2048, runtime_image: None, service_scopes: Vec::new(),
            agent_provider: AgentProvider::Codex, model_access: ModelAccess::ChronoaiManaged,
            max_workspaces: 4, max_agents_per_workspace: 8, workspace_profiles: Vec::new(),
            software_install_commands: Vec::new(), environment_variables: Vec::new(),
        },
    };
    let replay = same_sandbox_profile_snapshot(&current, &current);
    let changed = same_sandbox_profile_snapshot(&current, &updated);
    assert(replay && !changed);
}

}
