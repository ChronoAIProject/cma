use super::agent::retained_optional_text;

verus! {

pub enum RetainedWorkspaceLocation {
    Snapshot(Seq<char>, Option<Seq<char>>, Option<Seq<char>>),
    PublicSnapshot(Seq<char>, Seq<char>, Seq<char>),
    Repository(Seq<char>, Option<Seq<char>>),
    Directory(Seq<char>),
}

pub open spec fn workspace_location_identity(value: &WorkspaceLocation) -> RetainedWorkspaceLocation {
    match value {
        WorkspaceLocation::RepositorySnapshot { url, reference, connection_id } =>
            RetainedWorkspaceLocation::Snapshot(url@, retained_optional_text(reference), retained_optional_text(connection_id)),
        WorkspaceLocation::PublicRepositorySnapshot { url, commit, operation_id } =>
            RetainedWorkspaceLocation::PublicSnapshot(url@, commit@, operation_id@),
        WorkspaceLocation::GitRepository { url, reference } =>
            RetainedWorkspaceLocation::Repository(url@, retained_optional_text(reference)),
        WorkspaceLocation::Directory { name } =>
            RetainedWorkspaceLocation::Directory(name@),
    }
}

pub open spec fn location_text_equality_rule(left: &Option<String>, right: &Option<String>, equal: bool) -> bool {
    equal == (retained_optional_text(left) == retained_optional_text(right))
}

pub open spec fn workspace_location_equality_rule(left: &WorkspaceLocation, right: &WorkspaceLocation, equal: bool) -> bool {
    equal == (workspace_location_identity(left) == workspace_location_identity(right))
}

pub open spec fn workspace_base_matches(left: &WorkspaceProfileContent, right: &WorkspaceProfileContent) -> bool {
    left.name@ == right.name@
        && workspace_location_identity(&left.location) == workspace_location_identity(&right.location)
        && left.agent_profiles@.len() == right.agent_profiles@.len()
}

pub open spec fn workspace_commands_match(left: &WorkspaceProfileContent, right: &WorkspaceProfileContent) -> bool {
    left.setup_commands@.len() == right.setup_commands@.len()
        && forall|i: int| 0 <= i < left.setup_commands@.len()
            ==> #[trigger] left.setup_commands@[i]@ == right.setup_commands@[i]@
}

pub open spec fn agent_profile_reference(value: &AgentProfileRef) -> (Seq<char>, u32) {
    (value.id.0@, value.revision)
}

pub open spec fn workspace_profile_equality_rule(
    left: &WorkspaceProfileContent, right: &WorkspaceProfileContent, equal: bool,
) -> bool {
    equal == (workspace_base_matches(left, right) && workspace_commands_match(left, right)
        && forall|i: int| 0 <= i < left.agent_profiles@.len()
            ==> #[trigger] agent_profile_reference(&left.agent_profiles@[i])
                == agent_profile_reference(&right.agent_profiles@[i]))
}

pub open spec fn workspace_profile_snapshot_equality_rule(
    left: &WorkspaceProfileSnapshot, right: &WorkspaceProfileSnapshot, equal: bool,
) -> bool {
    equal == ((left.id.0@, left.revision, left.digest@)
        == (right.id.0@, right.revision, right.digest@)
        && workspace_profile_equality_rule(&left.content, &right.content, true))
}

pub open spec fn workspace_credential_marker_bytes() -> Seq<u8> {
    vstd::utf8::encode_utf8("# cma:after-credentials\n"@)
}

pub open spec fn workspace_marked_for_credentials(command: Seq<char>) -> bool {
    let bytes = vstd::utf8::encode_utf8(command);
    let marker = workspace_credential_marker_bytes();
    bytes.len() >= marker.len() && bytes.take(marker.len() as int) =~= marker
}

pub open spec fn workspace_credential_marker_rule(command: Seq<char>, marked: bool) -> bool {
    marked == workspace_marked_for_credentials(command)
}

pub open spec fn workspace_phase_commands(commands: Seq<String>, after_credentials: bool) -> Seq<String> {
    commands.filter(|command: String| workspace_marked_for_credentials(command@) == after_credentials)
}

pub open spec fn workspace_command_phase_rule(
    commands: Seq<String>, after_credentials: bool, selected: Seq<String>,
) -> bool {
    selected == workspace_phase_commands(commands, after_credentials)
}

}
