//! Reauthorize the exact requested parent before replaying a lifecycle receipt.

use crate::lifecycle_authority_rules::{
    lifecycle_contextual_parent, lifecycle_replay_sandbox_access, lifecycle_retained_parent,
    ContextualParent, ReplaySandboxRead, ReplaySandboxRefusal,
};
use layer2_core::{
    resource_access::ResourceActor,
    sandbox::{SandboxService, SandboxServiceError, WorkspaceService, WorkspaceServiceError},
    Caller, SandboxId, SubjectId, WorkspaceId,
};
use std::future::Future;

pub struct ReplayParent<'a> {
    pub workspace: Option<&'a str>,
    pub sandbox: Option<&'a str>,
    pub recorded_sandbox: Option<&'a str>,
}

#[derive(Debug)]
pub enum ReplayParentError {
    Forbidden,
    Workspace(WorkspaceServiceError),
    Sandbox(SandboxServiceError),
}

// formal: blocked — Bind the authenticated Workspace and Sandbox read ports for authorize_replay_parent. | lifecycle_authority::contextual_replay_reads_only_the_admitted_parent
pub async fn authorize_contextual_replay(
    sandboxes: &SandboxService,
    workspaces: &WorkspaceService,
    caller: &Caller,
    actor: Option<&ResourceActor>,
    requested: ReplayParent<'_>,
) -> Result<(), ReplayParentError> {
    authorize_replay_parent(
        caller,
        actor,
        requested,
        |id| async move { workspaces.read(caller, &id).await.map(|row| row.sandbox_id) },
        |id| async move { sandboxes.read(caller, &id).await.map(|_| ()) },
    )
    .await
}

// formal: blocked — Authenticated async reads follow lifecycle_contextual_parent and lifecycle_retained_parent. lifecycle_replay_sandbox_access selects the final result. | lifecycle_authority::contextual_replay_reads_only_the_admitted_parent
pub async fn authorize_replay_parent<W, S>(
    caller: &Caller,
    actor: Option<&ResourceActor>,
    requested: ReplayParent<'_>,
    read_workspace: impl FnOnce(WorkspaceId) -> W,
    read_sandbox: impl FnOnce(SandboxId) -> S,
) -> Result<(), ReplayParentError>
where
    W: Future<Output = Result<SandboxId, WorkspaceServiceError>>,
    S: Future<Output = Result<(), SandboxServiceError>>,
{
    let parent = match lifecycle_contextual_parent(
        requested.workspace,
        requested.sandbox,
        actor.map(|actor| actor.ordinary_subject().map(SubjectId::as_str)),
        caller.subject.as_str(),
    ) {
        ContextualParent::NoParent => return Ok(()),
        ContextualParent::Forbidden => return Err(ReplayParentError::Forbidden),
        ContextualParent::Workspace(id) => read_workspace(WorkspaceId(id.to_owned()))
            .await
            .map_err(ReplayParentError::Workspace)?,
        ContextualParent::Sandbox(id) => SandboxId(id.to_owned()),
    };
    if !lifecycle_retained_parent(requested.recorded_sandbox, parent.as_str()) {
        return Err(ReplayParentError::Forbidden);
    }
    lifecycle_replay_sandbox_access(sandbox_read_observation(read_sandbox(parent).await)).map_err(
        |refusal| match refusal {
            ReplaySandboxRefusal::Forbidden => ReplayParentError::Forbidden,
            ReplaySandboxRefusal::Service(error) => ReplayParentError::Sandbox(error),
        },
    )
}

// formal: blocked — Project the Layer 2 read variant and preserve its original error payload for lifecycle_replay_sandbox_access. | lifecycle_authority::contextual_replay_reads_only_the_admitted_parent
fn sandbox_read_observation(
    result: Result<(), SandboxServiceError>,
) -> ReplaySandboxRead<SandboxServiceError> {
    match result {
        Ok(()) => ReplaySandboxRead::Accessible,
        Err(SandboxServiceError::NotFound) => ReplaySandboxRead::Missing,
        Err(error) => ReplaySandboxRead::Failed(error),
    }
}
