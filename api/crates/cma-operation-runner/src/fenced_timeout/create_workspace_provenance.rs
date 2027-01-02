//! Select exact mutation provenance after the retained Home attachment is inspected.

use super::create_workspace_runtime::WorkspaceMutationTarget;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("create_workspace_provenance_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WorkspaceProvenance<'a, I> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub boot: &'a str,
    pub home_identity: I,
    pub originating_fence: u64,
    pub workspace_id: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum WorkspaceProvenanceError<E> {
    Conflict,
    NotReady,
    Corrupt(E),
}

// Rule — Refuse parent conflict and missing receiver at the selected target. A target with no attached Home is not ready; its validation or identity encoding error is corrupt with the exact error. Success retains all receiver coordinates, the original fence and exact identity, with no slot-scoped Workspace ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_provenance_result(target, result)))]
pub fn workspace_provenance<'a, I, E>(
    target: WorkspaceMutationTarget<'a, Option<Result<I, E>>>,
) -> Result<WorkspaceProvenance<'a, I>, WorkspaceProvenanceError<E>> {
    match target {
        WorkspaceMutationTarget::Conflict => Err(WorkspaceProvenanceError::Conflict),
        WorkspaceMutationTarget::NotReady => Err(WorkspaceProvenanceError::NotReady),
        WorkspaceMutationTarget::Target {
            sandbox,
            generation,
            boot,
            home,
            originating_fence,
        } => {
            let identity = home.ok_or(WorkspaceProvenanceError::NotReady)?;
            let home_identity = match identity {
                Ok(identity) => identity,
                Err(error) => return Err(WorkspaceProvenanceError::Corrupt(error)),
            };
            Ok(WorkspaceProvenance {
                sandbox,
                generation,
                boot,
                home_identity,
                originating_fence,
                workspace_id: None,
            })
        }
    }
}
