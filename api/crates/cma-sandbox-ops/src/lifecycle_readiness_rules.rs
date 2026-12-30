//! Bounded polling and exact repository and retained parent readiness.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_readiness_rules_spec.rs");

// Rule — A takeover read retries only on temporary store unavailability, at 100 and 250 milliseconds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_takeover_retry_rule(attempt, temporary, result)))]
pub fn lifecycle_takeover_retry(attempt: u8, temporary: bool) -> Option<u64> {
    if !temporary {
        return None;
    }
    match attempt {
        0 => Some(100),
        1 => Some(250),
        _ => None,
    }
}

// Rule — A warm readiness poll uses 25ms for the first three elapsed seconds, 100ms until ten seconds and 500ms thereafter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_readiness_delay_rule(seconds, result)))]
pub fn lifecycle_readiness_delay(seconds: u64) -> u64 {
    match seconds {
        0..=2 => 25,
        3..=9 => 100,
        _ => 500,
    }
}

// Rule — New public repository allocation requires the writer, managed preflight and an explicitly qualified image.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_public_allocation_rule(writer, managed, image, result)))]
pub fn lifecycle_public_allocation(writer: bool, managed: bool, image: bool) -> bool {
    writer && managed && image
}

// Rule — Public repository resolution is an initial task with no existing allocation and current allocation authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_public_initial_rule(message, allocated, enabled, result)))]
pub fn lifecycle_public_initial(message: bool, allocated: bool, enabled: bool) -> bool {
    message && !allocated && enabled
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParentReadiness {
    Pending,
    Ready,
    List,
}

// Rule — Only an active Sandbox admits a ready Workspace; an exact observed Workspace never requires listing siblings.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_parent_readiness_rule(active, workspace, result)))]
pub fn lifecycle_parent_readiness(active: bool, workspace: Option<bool>) -> ParentReadiness {
    if !active {
        return ParentReadiness::Pending;
    }
    match workspace {
        Some(true) => ParentReadiness::Ready,
        Some(false) => ParentReadiness::Pending,
        None => ParentReadiness::List,
    }
}

// Rule — A Git commit pin is 40 or 64 ASCII hex digits, including uppercase (Git hash-function-transition and v2.52.0 hex-ll.c).
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_commit_rule(commit, result)))]
#[allow(clippy::manual_is_ascii_check)]
pub fn lifecycle_commit(commit: &[u8]) -> bool {
    if !matches!(commit.len(), 40 | 64) {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        commit.len() == 40 || commit.len() == 64,
        0 <= index <= commit.len(),
        forall|j: int| 0 <= j < index ==> commit_hex(commit@[j]),
        decreases commit.len() - index,
    ))]
    while index < commit.len() {
        let byte = commit[index];
        if !matches!(byte, b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F') {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceObservation {
    ObserveParent,
    ColdSandboxTimeout,
    RepositoryFailure,
    WorkspaceFailure,
}

// Rule — A failed Workspace takes precedence; only the original timeout or repository category gets a specific diagnostic.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_observation_rule(failed, class, result)))]
pub fn workspace_observation(failed: bool, class: Option<&[u8]>) -> WorkspaceObservation {
    use crate::rules::byte_prefix;
    if !failed {
        return WorkspaceObservation::ObserveParent;
    }
    let Some(class) = class else {
        return WorkspaceObservation::WorkspaceFailure;
    };
    let timeout: &[u8] = b"sandbox_create_timeout";
    if class.len() == timeout.len() && byte_prefix(class, timeout) {
        WorkspaceObservation::ColdSandboxTimeout
    } else if byte_prefix(class, b"repository_") {
        WorkspaceObservation::RepositoryFailure
    } else {
        WorkspaceObservation::WorkspaceFailure
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxObservation {
    Accepted,
    WorkspaceBelongsToAnotherSandbox,
    SandboxFailed,
}

// Rule — An exact Workspace must belong to the requested Sandbox before the Sandbox lifecycle is considered.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_observation_rule(workspace_parent, requested, terminal, result)))]
pub fn sandbox_observation(
    workspace_parent: Option<&str>,
    requested: &str,
    terminal: bool,
) -> SandboxObservation {
    if !crate::lifecycle_authority_rules::lifecycle_retained_parent(workspace_parent, requested) {
        SandboxObservation::WorkspaceBelongsToAnotherSandbox
    } else if terminal {
        SandboxObservation::SandboxFailed
    } else {
        SandboxObservation::Accepted
    }
}

// Rule — A sibling read uses the earliest ready Workspace in the supplied page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures first_ready_workspace_rule(ready, result)))]
pub fn first_ready_workspace(ready: &[bool]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= ready.len(),
        forall|i: int| 0 <= i < index ==> !ready@[i],
        decreases ready.len() - index,
    ))]
    while index < ready.len() {
        if ready[index] {
            return Some(index);
        }
        index += 1;
    }
    None
}
