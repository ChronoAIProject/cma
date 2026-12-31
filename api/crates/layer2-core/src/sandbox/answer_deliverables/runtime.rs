use super::*;
use crate::sandbox::agent_access::AgentAccessError;
use crate::sandbox::agent_access_tool::AgentAccessToolAuthenticator;
use crate::{Authorization, Capability};
use cma_documents::deliverable_path_policy::{
    deliverable_fallback, deliverable_home_offset, deliverable_path_route, DeliverablePathRoute,
};

impl AnswerDeliverableService {
    pub async fn describe_for_agent(
        &self,
        auth: &dyn AgentAccessToolAuthenticator,
        capability: &str,
        resource: DeliverableResource,
    ) -> Result<DeliverableDescription, DeliverableError> {
        if matches!(resource, DeliverableResource::Document { .. }) {
            return Err(DeliverableError::Invalid);
        }
        let requester = auth
            .authenticate(capability)
            .await
            .map_err(authority_error)?;
        let caller = Caller::new(
            requester.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let lineage = self.reads.lineage(&caller, &requester.agent_id).await?;
        if lineage.agent.created_at != requester.creation.agent_created_at
            || lineage.agent.creation_fingerprint != requester.creation.creation_fingerprint
            || lineage.agent.conversation.conversation_id.as_ref() != Some(&requester.conversation)
            || lineage.agent.workspace_id != requester.creation.workspace_id
            || lineage.agent.worktree_id != requester.creation.worktree_id
            || lineage.sandbox.id != requester.sandbox_id
            || lineage.sandbox.created_at != requester.creation.sandbox_created_at
            || lineage.sandbox.runtime.as_ref() != Some(&requester.runtime)
        {
            return Err(DeliverableError::NotFound);
        }
        let access = DeliverableAccess {
            caller: &caller,
            context: None,
            credential: None,
            document_token: None,
        };
        let result = match resource {
            DeliverableResource::LiveFile { path } => {
                Box::pin(self.describe_agent_file(
                    &access,
                    &requester.agent_id,
                    &lineage.worktree,
                    &path,
                ))
                .await?
            }
            resource => Box::pin(self.describe(&access, &requester.agent_id, resource)).await?,
        };
        if auth
            .authenticate(capability)
            .await
            .map_err(authority_error)?
            != requester
        {
            return Err(DeliverableError::NotFound);
        }
        Ok(result)
    }
}

impl AnswerDeliverableService {
    /// An Agent works inside its own worktree and is not told that worktree's
    /// home-relative prefix, so it naturally names a file it produced relative
    /// to its working directory, as `./name`, or by its absolute path. Accept
    /// those forms by resolving them to the file API's /home-relative path.
    /// An existing path relative to /home wins when both candidates exist.
    /// Every candidate stays within the Agent's own home and authority, and the
    /// verified reference records the resolved path.
    // formal: blocked — Self::describe awaits authorized runtime file I/O. The proved route and fallback require the original ASCII prefix and the observed first read result.
    async fn describe_agent_file(
        &self,
        access: &DeliverableAccess<'_>,
        agent: &AgentId,
        worktree: &crate::sandbox::Worktree,
        path: &str,
    ) -> Result<DeliverableDescription, DeliverableError> {
        use crate::sandbox::workspace::SANDBOX_HOME;
        let live = |path: String| DeliverableResource::LiveFile { path };
        let root = SANDBOX_HOME.trim_end_matches('/');
        let relative =
            match deliverable_path_route(path.as_bytes(), SANDBOX_HOME.as_bytes(), root.as_bytes())
            {
                DeliverablePathRoute::RefuseRoot => {
                    return Err(DeliverableError::File(AgentFileError::Invalid));
                }
                DeliverablePathRoute::HomeRelative(offset) => {
                    return Box::pin(self.describe(access, agent, live(path[offset..].to_owned())))
                        .await;
                }
                DeliverablePathRoute::Relative(offset) => &path[offset..],
            };
        // Each candidate read can hold substantial verification state while pending.
        let first = Box::pin(self.describe(access, agent, live(relative.to_owned()))).await;
        let Some(offset) =
            deliverable_home_offset(worktree.path.as_bytes(), SANDBOX_HOME.as_bytes())
        else {
            return first;
        };
        let prefix = &worktree.path[offset..];
        let not_found = matches!(
            &first,
            Err(DeliverableError::File(AgentFileError::NotFound))
        );
        if deliverable_fallback(relative.as_bytes(), Some(prefix.as_bytes()), not_found) {
            Box::pin(self.describe(access, agent, live(format!("{prefix}/{relative}")))).await
        } else {
            first
        }
    }
}

fn authority_error(error: AgentAccessError) -> DeliverableError {
    if matches!(error, AgentAccessError::Unavailable) {
        DeliverableError::Unavailable
    } else {
        DeliverableError::NotFound
    }
}
