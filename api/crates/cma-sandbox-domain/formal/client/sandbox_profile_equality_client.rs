use cma_sandbox_contract::provider_selection::AgentProvider;
use cma_sandbox_domain::profiles::{
    environment_namespace_reserved, profile_environment_refusal, same_sandbox_profile, same_sandbox_profile_snapshot,
    ModelAccess, SandboxProfileContent, SandboxProfileSnapshot,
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

pub fn check_profile_environment(
    name: &str, value: &str, runtime_names: &[&str], provider_names: &[&str],
) {
    let refused = profile_environment_refusal(name, value, runtime_names, provider_names);
    assert(name@ == "PATH"@ ==> refused is Some && refused->0 is ReservedName);
    assert(name@ == "HOME"@ ==> refused is Some && refused->0 is ReservedName);
    assert(refused is None ==> forall|i: int| 0 <= i < value@.len() ==> #[trigger] value@[i] != '\0'); // checks profile_environment_rule with sandbox_profile_equality_client::check_profile_environment in binding_sandbox_profile_equality::sandbox_profile_environment_preserves_reserved_name_precedence
    let no_names: &[&str] = &[];
    proof {
        reveal_strlit("A");
        reveal_strlit("PATH");
        reveal_strlit("HOME");
        reveal_strlit("");
        reveal_strlit("\0");
        let empty = Seq::<char>::empty();
        assert("A"@ =~= empty.push('A'));
        vstd::utf8::encode_utf8_push(empty, 'A');
        assert((65u32 & 0x7Fu32) == 65u32) by(bit_vector);
        assert(vstd::utf8::leading_byte_width_1('A' as u32) == b'A');
        let bytes = vstd::utf8::encode_utf8("A"@);
        assert(bytes =~= seq![b'A']);
        assert(bytes.len() == 1 && bytes[0] == b'A');
        assert(no_names@.len() == 0);
        assert("A"@ != "PATH"@ && "A"@ != "HOME"@);
        assert(cma_sandbox_domain::profiles::environment_name_allowed("A"@, no_names@, no_names@));
        assert(""@.len() == 0);
        assert("\0"@.len() == 1 && "\0"@[0] == '\0');
        assert(exists|i: int| 0 <= i < "\0"@.len() && #[trigger] "\0"@[i] == '\0');
    }
    let clean = profile_environment_refusal("A", "", no_names, no_names);
    let null = profile_environment_refusal("A", "\0", no_names, no_names);
    let reserved = profile_environment_refusal("PATH", "\0", no_names, no_names);
    assert(clean is None);
    assert(null is Some && null->0 is NullValue);
    assert(reserved is Some && reserved->0 is ReservedName);
}

pub fn check_environment_namespace() {
    let near = [b'C', b'H', b'R', b'O', b'N', b'O', b'X'];
    let original = [b'C', b'H', b'R', b'O', b'N', b'O', b'_', b'X'];
    let ordinary = environment_namespace_reserved(&near);
    let reserved = environment_namespace_reserved(&original);
    assert(!ordinary && reserved); // checks environment_namespace_rule with sandbox_profile_equality_client::check_environment_namespace in binding_sandbox_profile_equality::sandbox_profile_environment_preserves_reserved_name_precedence
}

}
