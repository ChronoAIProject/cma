use super::agent::retained_optional_text;

verus! {

pub open spec fn sandbox_profile_header_matches(left: &SandboxProfileContent, right: &SandboxProfileContent) -> bool {
    let capacities = |value: &SandboxProfileContent| (
        value.cpu_millis, value.memory_mib, value.max_workspaces, value.max_agents_per_workspace,
    );
    capacities(left) == capacities(right)
        && left.agent_provider == right.agent_provider && left.model_access == right.model_access
        && retained_optional_text(&left.runtime_image) == retained_optional_text(&right.runtime_image)
        && left.service_scopes@.len() == right.service_scopes@.len()
        && left.workspace_profiles@.len() == right.workspace_profiles@.len()
        && left.software_install_commands@.len() == right.software_install_commands@.len()
        && left.environment_variables@.len() == right.environment_variables@.len()
}

pub open spec fn sandbox_service_scopes_match(left: &SandboxProfileContent, right: &SandboxProfileContent) -> bool {
    forall|i: int| 0 <= i < left.service_scopes@.len()
        ==> #[trigger] left.service_scopes@[i].0@ == right.service_scopes@[i].0@
}

pub open spec fn workspace_profile_reference(value: &WorkspaceProfileRef) -> (Seq<char>, u32) {
    (value.id.0@, value.revision)
}

pub open spec fn sandbox_workspace_references_match(left: &SandboxProfileContent, right: &SandboxProfileContent) -> bool {
    forall|i: int| 0 <= i < left.workspace_profiles@.len()
        ==> #[trigger] workspace_profile_reference(&left.workspace_profiles@[i])
            == workspace_profile_reference(&right.workspace_profiles@[i])
}

pub open spec fn sandbox_install_commands_match(left: &SandboxProfileContent, right: &SandboxProfileContent) -> bool {
    forall|i: int| 0 <= i < left.software_install_commands@.len()
        ==> #[trigger] left.software_install_commands@[i]@ == right.software_install_commands@[i]@
}

pub open spec fn environment_variable_identity(value: &EnvironmentVariable) -> (Seq<char>, Seq<char>) {
    (value.name@, value.value@)
}

pub open spec fn sandbox_profile_equality_rule(left: &SandboxProfileContent, right: &SandboxProfileContent, equal: bool) -> bool {
    equal == (sandbox_profile_header_matches(left, right)
        && sandbox_service_scopes_match(left, right)
        && sandbox_workspace_references_match(left, right)
        && sandbox_install_commands_match(left, right)
        && forall|i: int| 0 <= i < left.environment_variables@.len()
            ==> #[trigger] environment_variable_identity(&left.environment_variables@[i])
                == environment_variable_identity(&right.environment_variables@[i]))
}

pub open spec fn sandbox_profile_snapshot_equality_rule(
    left: &SandboxProfileSnapshot, right: &SandboxProfileSnapshot, equal: bool,
) -> bool {
    equal == ((left.id.0@, left.revision, left.digest@, left.always_on)
        == (right.id.0@, right.revision, right.digest@, right.always_on)
        && sandbox_profile_equality_rule(&left.content, &right.content, true))
}


pub open spec fn environment_name_byte(byte: u8) -> bool {
    (65 <= byte <= 90) || (48 <= byte <= 57) || byte == 95
}

pub open spec fn environment_namespace() -> Seq<u8> {
    seq![67u8, 72u8, 82u8, 79u8, 78u8, 79u8, 95u8]
}

pub open spec fn environment_namespace_rule(name: Seq<u8>, reserved: bool) -> bool {
    reserved == (name.len() >= environment_namespace().len()
        && name.take(environment_namespace().len() as int) =~= environment_namespace())
}

pub open spec fn environment_name_allowed(
    name: Seq<char>, service_names: Seq<&str>, provider_names: Seq<&str>,
) -> bool {
    let bytes = vstd::utf8::encode_utf8(name);
    &&& bytes.len() > 0
    &&& (65 <= bytes[0] <= 90 || bytes[0] == 95)
    &&& forall|i: int| 0 <= i < bytes.len() ==> environment_name_byte(#[trigger] bytes[i])
    &&& name != "PATH"@ && name != "HOME"@
    &&& forall|i: int| 0 <= i < service_names.len() ==> (#[trigger] service_names[i])@ != name
    &&& forall|i: int| 0 <= i < provider_names.len() ==> (#[trigger] provider_names[i])@ != name
    &&& environment_namespace_rule(bytes, false)
}

pub open spec fn profile_environment_rule(
    name: Seq<char>, value: Seq<char>, service_names: Seq<&str>, provider_names: Seq<&str>,
    result: Option<EnvironmentRefusal>,
) -> bool {
    let valid_name = environment_name_allowed(name, service_names, provider_names);
    let has_null = exists|i: int| 0 <= i < value.len() && #[trigger] value[i] == '\0';
    match result {
        Some(EnvironmentRefusal::ReservedName) => !valid_name,
        Some(EnvironmentRefusal::NullValue) => valid_name && has_null,
        None => valid_name && !has_null,
    }
}

}
