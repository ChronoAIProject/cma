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

pub open spec fn public_snapshot_operation_byte(byte: u8) -> bool {
    (48 <= byte <= 57) || (65 <= byte <= 90) || (97 <= byte <= 122) || byte == 95 || byte == 45
}

pub open spec fn public_snapshot_commit_byte(byte: u8) -> bool {
    (48 <= byte <= 57) || (97 <= byte <= 102)
}

pub open spec fn public_snapshot_fields_rule(
    operation_id: Seq<char>, commit: Seq<char>, result: Option<PublicSnapshotRefusal>,
) -> bool {
    let operation = vstd::utf8::encode_utf8(operation_id);
    let commit_bytes = vstd::utf8::encode_utf8(commit);
    let operation_valid = 1 <= operation.len() <= 128
        && forall|i: int| 0 <= i < operation.len() ==> public_snapshot_operation_byte(#[trigger] operation[i]);
    let commit_valid = commit_bytes.len() == 40
        && forall|i: int| 0 <= i < commit_bytes.len() ==> public_snapshot_commit_byte(#[trigger] commit_bytes[i]);
    match result {
        Some(PublicSnapshotRefusal::OperationId) => !operation_valid,
        Some(PublicSnapshotRefusal::Commit) => operation_valid && !commit_valid,
        None => operation_valid && commit_valid,
    }
}

pub open spec fn workspace_reference_scalar(scalar: char) -> bool {
    let code = scalar as u32;
    !scalar.is_whitespace() && !(code <= 31 || code == 127)
}

pub open spec fn workspace_repository_reference_rule(reference: Option<&str>, allowed: bool) -> bool {
    allowed == match reference {
        None => true,
        Some(reference) => {
            let bytes = vstd::utf8::encode_utf8(reference@);
            &&& 1 <= bytes.len() <= 255
            &&& bytes[0] != b'-'
            &&& forall|i: int| 0 <= i < reference@.len()
                ==> workspace_reference_scalar(#[trigger] reference@[i])
        },
    }
}

pub open spec fn github_workspace_authority() -> Seq<u8> {
    vstd::utf8::encode_utf8("https://github.com"@)
}

pub open spec fn workspace_github_authority_rule(url: Seq<char>, allowed: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(url);
    let authority = github_workspace_authority();
    let count = authority.len() as int;
    allowed == {
        &&& bytes.len() >= count
        &&& bytes.take(count) =~= authority
        &&& (bytes.len() == count || bytes[count] == b'/' || bytes[count] == b'?' || bytes[count] == b'#')
    }
}

pub open spec fn workspace_repository_segment_count(path: Seq<u8>, end: nat) -> nat
    decreases end,
{
    if end == 0 {
        0
    } else {
        let previous = (end - 1) as nat;
        workspace_repository_segment_count(path, previous) +
            if path[previous as int] != b'/'
                && (previous == 0 || path[previous as int - 1] == b'/') {
                1nat
            } else { 0nat }
    }
}

pub open spec fn workspace_repository_path_rule(path: Seq<char>, allowed: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(path);
    allowed == (workspace_repository_segment_count(bytes, bytes.len()) == 2)
}

}
