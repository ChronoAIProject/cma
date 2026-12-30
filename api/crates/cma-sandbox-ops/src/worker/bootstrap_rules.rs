//! Cold Create authorization, source and admitted runtime image selection.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("bootstrap_rules_spec.rs");

// Rule — Cold Bootstrap requires the exact provisioning execution and the original positive origin under the current fence, with generation-one credential custody.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bootstrap_authority_rule(provisioning, target, sandbox, sandbox_resource, provision, executing, origin, fence, operation, credential_generation, result)))]
#[allow(clippy::too_many_arguments)]
pub fn bootstrap_authority(
    provisioning: bool,
    target: &str,
    sandbox: &str,
    sandbox_resource: bool,
    provision: bool,
    executing: bool,
    origin: u64,
    fence: u64,
    operation: &str,
    credential_generation: Option<u64>,
) -> bool {
    provisioning
        && target == sandbox
        && sandbox_resource
        && provision
        && executing
        && origin != 0
        && origin <= fence
        && !operation.is_empty()
        && credential_generation == Some(1)
}

// Rule — A cold Bootstrap targets the generation recorded by the current binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bootstrap_binding_rule(bound, admitted, result)))]
pub fn bootstrap_binding(bound: Option<u64>, admitted: u64) -> bool {
    bound == Some(admitted)
}

// Rule — A literal Git commit consists of 40 or 64 ASCII hexadecimal bytes in either case.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures commit_valid_rule(commit, result)))]
#[allow(clippy::manual_range_contains, clippy::manual_is_ascii_check)]
pub fn commit_valid(commit: &[u8]) -> bool {
    if commit.len() != 40 && commit.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        commit.len() == 40 || commit.len() == 64,
        0 <= index <= commit.len(),
        forall |j: int| 0 <= j < index ==> hex_byte(commit@[j]),
        decreases commit.len() - index,
    ))]
    while index < commit.len() {
        let b = commit[index];
        if !(b'0' <= b && b <= b'9' || b'a' <= b && b <= b'f' || b'A' <= b && b <= b'F') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum BootstrapSource<'a> {
    Repository(Option<&'a [u8]>),
    PublicRepository,
    NoSource,
}

// Rule — A private repository receipt supplies a commit, honoring a literal commit pin with ASCII case folding. Public repository receipt validation stays with the wire codec, and Init or Clone carries no source commit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bootstrap_source_rule(source, actual, result)))]
pub fn bootstrap_source(source: BootstrapSource<'_>, actual: Option<&[u8]>) -> bool {
    match source {
        BootstrapSource::PublicRepository => true,
        BootstrapSource::NoSource => actual.is_none(),
        BootstrapSource::Repository(reference) => match actual {
            None => false,
            Some(commit) => match reference {
                Some(pin) if commit_valid(pin) => {
                    crate::review_rules::ascii_case_equal(pin, commit)
                }
                _ => true,
            },
        },
    }
}

// Rule — The published Workspace path is exactly the admitted Home path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bootstrap_path_rule(actual, expected, result)))]
pub fn bootstrap_path(actual: &str, expected: &str) -> bool {
    actual == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum BootstrapImage<'a> {
    Desktop(&'a str),
    Machine(&'a str),
}

// Rule — A trigger-pinned image takes precedence over the profile image. The recorded managed image origin determines the lane; other origins have no pinned managed release.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bootstrap_image_rule(trigger, profile, desktop, machine, result)))]
pub fn bootstrap_image<'a>(
    trigger: Option<&'a str>,
    profile: Option<&'a str>,
    desktop: bool,
    machine: bool,
) -> Option<BootstrapImage<'a>> {
    let image = match (trigger, profile) {
        (Some(image), _) | (None, Some(image)) => image,
        (None, None) => return None,
    };
    if desktop {
        Some(BootstrapImage::Desktop(image))
    } else if machine {
        Some(BootstrapImage::Machine(image))
    } else {
        None
    }
}

// Rule — Published source commits use the canonical lowercase hexadecimal encoding in either supported Git object width.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lowercase_commit_rule(commit, result)))]
#[allow(clippy::manual_range_contains, clippy::manual_is_ascii_check)]
pub fn lowercase_commit(commit: &[u8]) -> bool {
    if commit.len() != 40 && commit.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        commit.len() == 40 || commit.len() == 64,
        0 <= index <= commit.len(),
        forall |j: int| 0 <= j < index ==> lowercase_hex(commit@[j]),
        decreases commit.len() - index,
    ))]
    while index < commit.len() {
        let b = commit[index];
        if !(b'0' <= b && b <= b'9' || b'a' <= b && b <= b'f') {
            return false;
        }
        index += 1;
    }
    true
}

// Rule — The repository snapshot must publish a canonical source commit matching any admitted literal pin. Only a snapshot without a selected connection can publish an unpinned reference.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures snapshot_publication_rule(resolved, reference, connection, result)))]
pub fn snapshot_publication(resolved: &[u8], reference: Option<&[u8]>, connection: bool) -> bool {
    if !lowercase_commit(resolved) {
        return false;
    }
    match reference {
        Some(pin) if commit_valid(pin) => crate::review_rules::ascii_case_equal(resolved, pin),
        _ => !connection,
    }
}

// Rule — A public repository snapshot carries the exact admitted literal commit and the first parent's lifecycle Workspace profile origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures public_snapshot_publication_rule(resolved, admitted, profile_origin, parent_operation, admitted_operation, result)))]
pub fn public_snapshot_publication(
    resolved: &[u8],
    admitted: &[u8],
    profile_origin: InitialWorkspaceOrigin,
    parent_operation: Option<&str>,
    admitted_operation: &str,
) -> bool {
    lowercase_commit(resolved)
        && resolved.len() == admitted.len()
        && crate::rules::byte_prefix(resolved, admitted)
        && matches!(profile_origin, InitialWorkspaceOrigin::Profile)
        && parent_operation == Some(admitted_operation)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitialWorkspaceOrigin {
    Manual,
    Profile,
    Refused,
}

// Rule — If the Sandbox has an admitted first Workspace profile, its exact ID and revision are required; otherwise the Workspace is manual.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_profile_origin_rule(first, id, revision, result)))]
pub fn workspace_profile_origin(
    first: Option<(&str, u32)>,
    id: &str,
    revision: u32,
) -> InitialWorkspaceOrigin {
    match first {
        None => InitialWorkspaceOrigin::Manual,
        Some((profile_id, observed)) if profile_id == id && observed == revision => {
            InitialWorkspaceOrigin::Profile
        }
        Some(_) => InitialWorkspaceOrigin::Refused,
    }
}
