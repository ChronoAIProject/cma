//! Bind retained managed repository authorization and runtime image to the request.

use crate::credential_material_rules::{github_connection_matches, RepositoryRequirement};
use crate::outbox_debt_write_rules::debt_lease_text;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_managed_repository_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LifecycleManagedRepositoryRequest<'a> {
    pub owner: &'a str,
    pub repository: &'a str,
    pub requirement: RepositoryRequirement,
    pub connection: Option<&'a str>,
    pub commit: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct LifecycleManagedRepositoryPin<'a> {
    pub owner: &'a str,
    pub repository: &'a str,
    pub requirement: RepositoryRequirement,
    pub service: &'a str,
    pub connection: &'a str,
    pub commit: &'a str,
}

// Rule — Retained authorization must bind the same owner, repository, GitHub
// requirement, selected connection and commit. An omitted requested connection
// accepts the original pinned selection.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_managed_repository_matches_rule(request, retained, result)))]
pub fn lifecycle_managed_repository_matches(
    request: LifecycleManagedRepositoryRequest<'_>,
    retained: Option<LifecycleManagedRepositoryPin<'_>>,
) -> bool {
    let Some(pin) = retained else {
        return true;
    };
    let selected = match request.connection {
        Some(id) => id,
        None => pin.connection,
    };
    let same_requirement = matches!(
        (request.requirement, pin.requirement),
        (
            RepositoryRequirement::PublicRepositoryWrite,
            RepositoryRequirement::PublicRepositoryWrite
        ) | (
            RepositoryRequirement::PrivateRepositoryRead,
            RepositoryRequirement::PrivateRepositoryRead
        )
    );
    request.owner == pin.owner
        && request.repository == pin.repository
        && same_requirement
        && github_connection_matches(pin.service, pin.connection, selected)
        && match request.commit {
            Some(commit) => commit == pin.commit,
            None => false,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleManagedImage<'a> {
    Unconfigured,
    Unsupported,
    Qualified(&'a str),
}

// Rule — The retained image takes priority over the requested and default
// images. Only an exact request agreement and roster member may proceed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_managed_image_rule(configured, retained, requested, result)))]
pub fn lifecycle_managed_image<'a>(
    configured: Option<(&'a str, &[&'a str])>,
    retained: Option<&'a str>,
    requested: Option<&'a str>,
) -> LifecycleManagedImage<'a> {
    let Some((default, qualified)) = configured else {
        return LifecycleManagedImage::Unconfigured;
    };
    let selected = match (retained, requested) {
        (Some(image), _) | (None, Some(image)) => image,
        (None, None) => default,
    };
    let request_agrees = match requested {
        Some(request) => request == selected,
        None => true,
    };
    if !request_agrees || !debt_lease_text(qualified, selected) {
        return LifecycleManagedImage::Unsupported;
    }
    LifecycleManagedImage::Qualified(selected)
}
