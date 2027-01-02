//! Ordered observations before attaching the retained Workspace Runtime.

use super::create_workspace_rules::{workspace_parent_authority_fold, WorkspaceParentAuthority};
use super::create_workspace_runtime::{
    workspace_runtime_inspection, WorkspaceParentPolicy, WorkspaceRuntimeInspection,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_readiness_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceRuntimeParentRead<T> {
    StoreUnavailable,
    Missing,
    Found(T),
}

// Rule — A failed parent read reports store unavailability, an absent parent reports not-ready, and only a present Sandbox advances to the current work authority read.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_runtime_parent_read_result(observed, action)))]
pub fn workspace_runtime_parent_read<T, E>(
    observed: Result<Option<T>, E>,
) -> WorkspaceRuntimeParentRead<T> {
    match observed {
        Err(_) => WorkspaceRuntimeParentRead::StoreUnavailable,
        Ok(None) => WorkspaceRuntimeParentRead::Missing,
        Ok(Some(parent)) => WorkspaceRuntimeParentRead::Found(parent),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceRuntimeAuthorityRead<T> {
    Expired,
    Current(T),
}

// Rule — Failed current custody closes the attempt before any parent comparison; otherwise preserve the entire observed authority roster.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_runtime_authority_read_result(observed, action)))]
pub fn workspace_runtime_authority_read<T, E>(
    observed: Result<T, E>,
) -> WorkspaceRuntimeAuthorityRead<T> {
    match observed {
        Err(_) => WorkspaceRuntimeAuthorityRead::Expired,
        Ok(roster) => WorkspaceRuntimeAuthorityRead::Current(roster),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum WorkspaceRuntimeReadiness {
    ParentChanged,
    ParentRetired,
    NotReady,
    Inspect,
}

// Rule — Any relevant changed parent witness in the actual authority roster refuses before retirement or runtime readiness is interpreted. With no changed witness, preserve the parent policy's exact disposition.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures workspace_runtime_readiness_result(originals@, current, policy, action)))]
pub fn workspace_runtime_readiness(
    originals: &[Option<WorkspaceParentAuthority<'_>>],
    current: WorkspaceParentAuthority<'_>,
    policy: WorkspaceParentPolicy<'_>,
) -> WorkspaceRuntimeReadiness {
    if workspace_parent_authority_fold(originals, current) {
        return WorkspaceRuntimeReadiness::ParentChanged;
    }
    match workspace_runtime_inspection(policy) {
        WorkspaceRuntimeInspection::ParentRetired => WorkspaceRuntimeReadiness::ParentRetired,
        WorkspaceRuntimeInspection::NotReady => WorkspaceRuntimeReadiness::NotReady,
        WorkspaceRuntimeInspection::Inspect => WorkspaceRuntimeReadiness::Inspect,
    }
}
