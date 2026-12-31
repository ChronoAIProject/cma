//! Reauthorize the exact requested parent before replaying a lifecycle receipt.

use crate::lifecycle_authority_rules::{
    lifecycle_contextual_parent, lifecycle_retained_parent, ContextualParent,
};
use layer2_core::{
    resource_access::ResourceActor,
    sandbox::{SandboxService, SandboxServiceError, WorkspaceService, WorkspaceServiceError},
    Caller, SandboxId, SubjectId, WorkspaceId,
};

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

// formal: blocked — Authenticated Workspace and Sandbox service reads implement the route selected by lifecycle_contextual_parent. lifecycle_retained_parent checks the exact observed Sandbox before its access read. | lifecycle_authority::lifecycle_contextual_parent_rule
pub async fn authorize_contextual_replay(
    sandboxes: &SandboxService,
    workspaces: &WorkspaceService,
    caller: &Caller,
    actor: Option<&ResourceActor>,
    requested: ReplayParent<'_>,
) -> Result<(), ReplayParentError> {
    let parent = match lifecycle_contextual_parent(
        requested.workspace,
        requested.sandbox,
        actor.map(|actor| actor.ordinary_subject().map(SubjectId::as_str)),
        caller.subject.as_str(),
    ) {
        ContextualParent::NoParent => return Ok(()),
        ContextualParent::Forbidden => return Err(ReplayParentError::Forbidden),
        ContextualParent::Workspace(id) => {
            workspaces
                .read(caller, &WorkspaceId(id.to_owned()))
                .await
                .map_err(ReplayParentError::Workspace)?
                .sandbox_id
        }
        ContextualParent::Sandbox(id) => SandboxId(id.to_owned()),
    };
    if !lifecycle_retained_parent(requested.recorded_sandbox, parent.as_str()) {
        return Err(ReplayParentError::Forbidden);
    }
    match sandboxes.read(caller, &parent).await {
        Ok(_) => Ok(()),
        Err(SandboxServiceError::NotFound) => Err(ReplayParentError::Forbidden),
        Err(error) => Err(ReplayParentError::Sandbox(error)),
    }
}
