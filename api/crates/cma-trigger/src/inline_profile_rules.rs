//! Workspace location selection for inline Trigger profiles.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inline_profile_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineWorkspaceLocation<'a> {
    Directory,
    Repository(&'a str, Option<&'a str>),
}

// Rule — A configured repository keeps its exact URL and optional reference.
// The workspace uses a directory only when no repository was configured.
#[cfg_attr(verus_keep_ghost, verus_spec(location => ensures inline_workspace_location_result(repository,location)))]
pub fn inline_workspace_location<'a>(
    repository: Option<(&'a str, Option<&'a str>)>,
) -> InlineWorkspaceLocation<'a> {
    match repository {
        Some((url, reference)) => InlineWorkspaceLocation::Repository(url, reference),
        None => InlineWorkspaceLocation::Directory,
    }
}
