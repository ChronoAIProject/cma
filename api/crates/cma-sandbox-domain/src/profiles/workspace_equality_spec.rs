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

}
