verus! {

pub open spec fn inline_workspace_location_result(
    repository: Option<(&str, Option<&str>)>, location: InlineWorkspaceLocation,
) -> bool {
    match location {
        InlineWorkspaceLocation::Directory => repository is None,
        InlineWorkspaceLocation::Repository(url, reference) => repository == Some((url, reference)),
    }
}
}
