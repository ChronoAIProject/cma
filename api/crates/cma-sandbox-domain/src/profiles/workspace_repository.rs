use super::workspace::{
    workspace_github_authority_matches, workspace_repository_path_is_pair,
    workspace_repository_reference_allowed,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("workspace_repository_spec.rs");

/// Actual fields read from the URL parser for a retained repository location.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceRepositoryUrl<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: Option<&'a str>,
    pub port: Option<u16>,
    pub query: Option<&'a str>,
    pub fragment: Option<&'a str>,
    pub path: &'a str,
    pub has_segments: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceRepositoryRefusal {
    Url,
    Reference,
}

/// Refuse any malformed repository URL before checking the original optional reference.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures workspace_repository_url_rule(
    original, parsed, reference, refusal
)))]
pub fn workspace_repository_url_refusal(
    original: &str,
    parsed: Option<WorkspaceRepositoryUrl<'_>>,
    reference: Option<&str>,
) -> Option<WorkspaceRepositoryRefusal> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("https");
        reveal_strlit("github.com");
    }
    let Some(parsed) = parsed else {
        return Some(WorkspaceRepositoryRefusal::Url);
    };
    if parsed.scheme != "https"
        || !matches!(parsed.host, Some(host) if host == "github.com")
        || !workspace_github_authority_matches(original)
        || !parsed.username.is_empty()
        || parsed.password.is_some()
        || parsed.port.is_some()
        || parsed.query.is_some()
        || parsed.fragment.is_some()
        || !parsed.has_segments
        || !workspace_repository_path_is_pair(parsed.path)
    {
        return Some(WorkspaceRepositoryRefusal::Url);
    }
    if !workspace_repository_reference_allowed(reference) {
        return Some(WorkspaceRepositoryRefusal::Reference);
    }
    None
}
