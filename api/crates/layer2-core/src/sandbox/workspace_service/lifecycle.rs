//! Durable empty workspace admission for an existing Sandbox.
use super::*;
use crate::resource_access::ResourceActor;

impl WorkspaceService {
    pub async fn authorize_lifecycle_sandbox(
        &self,
        caller: &Caller,
        actor: Option<&ResourceActor>,
        id: &SandboxId,
    ) -> Result<Sandbox, WorkspaceServiceError> {
        require(caller)?;
        if actor.is_some_and(|actor| actor.ordinary_subject() != Some(&caller.subject)) {
            return Err(WorkspaceServiceError::Forbidden);
        }
        let sandbox = self.owned_sandbox(caller, id).await?;
        if !sandbox.accepts_creation_admission() {
            return Err(WorkspaceServiceError::SandboxNotReady);
        }
        self.connections.check_sandbox(&sandbox).await?;
        Ok(sandbox)
    }

    /// The operation origin and profile identity survive worker replacement.
    /// Transactional admission returns the same Workspace under concurrent retries.
    pub async fn create_for_lifecycle(
        &self,
        caller: &Caller,
        actor: Option<&ResourceActor>,
        sandbox_id: &SandboxId,
        profile: &WorkspaceProfileRef,
        operation_id: &str,
    ) -> Result<Workspace, WorkspaceServiceError> {
        self.create_lifecycle_workspace(caller, actor, sandbox_id, profile, operation_id, None)
            .await
    }

    pub async fn create_lifecycle_workspace(
        &self,
        caller: &Caller,
        actor: Option<&ResourceActor>,
        sandbox_id: &SandboxId,
        profile: &WorkspaceProfileRef,
        operation_id: &str,
        token: Option<&str>,
    ) -> Result<Workspace, WorkspaceServiceError> {
        if operation_id.is_empty()
            || operation_id.len() > 128
            || !operation_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            return Err(WorkspaceServiceError::InvalidOrigin);
        }
        let sandbox = self
            .authorize_lifecycle_sandbox(caller, actor, sandbox_id)
            .await?;
        let (owner, revision) = self.read_visible_revision(&caller.subject, profile).await?;
        // This entry point only creates the owner's empty, instruction-free workspace.
        if owner != caller.subject
            || !matches!(
                revision.content.location,
                WorkspaceLocation::Directory { .. }
            )
            || !revision.content.setup_commands.is_empty()
            || !revision.content.agent_profiles.is_empty()
        {
            return Err(WorkspaceServiceError::InvalidProfile(
                "lifecycle requires an owned empty workspace".into(),
            ));
        }
        self.admit_with_lifecycle_claim(
            &sandbox,
            &revision,
            WorkspaceOrigin::Lifecycle {
                operation_id: operation_id.into(),
            },
            WorkspaceAdmissionKind::Lifecycle,
            true,
            token.map(|token| (operation_id, token)),
        )
        .await
    }

    pub async fn create_profile_workspace(
        &self,
        sandbox: &Sandbox,
        profile: &WorkspaceProfileRef,
        index: u16,
    ) -> Result<Workspace, WorkspaceServiceError> {
        self.create_profile_workspace_with_claim(sandbox, profile, index, None)
            .await
    }

    pub async fn create_profile_workspace_with_claim(
        &self,
        sandbox: &Sandbox,
        profile: &WorkspaceProfileRef,
        index: u16,
        claim: Option<(&str, &str)>,
    ) -> Result<Workspace, WorkspaceServiceError> {
        if sandbox
            .profile
            .content
            .workspace_profiles
            .get(usize::from(index))
            != Some(profile)
        {
            return Err(WorkspaceServiceError::OriginConflict);
        }
        let revision = self.exact_revision(profile).await?;
        self.admit_with_lifecycle_claim(
            sandbox,
            &revision,
            WorkspaceOrigin::SandboxProfile { index },
            WorkspaceAdmissionKind::SandboxProfile,
            true,
            claim,
        )
        .await
    }
}
