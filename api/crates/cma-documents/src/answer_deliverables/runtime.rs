use super::*;
use crate::deliverable_path_policy::{
    deliverable_fallback, deliverable_home_offset, deliverable_path_route, DeliverablePathRoute,
};
use cma_types::{Authorization, Caller, Capability, SubjectId};

use crate::deliverable_runtime_authority::{
    deliverable_runtime_authority, runtime_deliverable_route, DeliverableRuntimeIdentity,
    RuntimeDeliverable, RuntimeDeliverableRoute,
};

pub struct DeliverableRuntimeRequester<'a> {
    pub owner: &'a SubjectId,
    pub agent_id: &'a AgentId,
    pub identity: DeliverableRuntimeIdentity<'a>,
}

pub struct DeliverableRuntimeLineage<'a> {
    pub worktree_path: &'a str,
    pub identity: DeliverableRuntimeIdentity<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliverableRuntimeRefusal {
    NotFound,
    Unavailable,
}

#[async_trait::async_trait]
pub trait DeliverableRuntimeAuth: Send + Sync {
    type Identity: Eq + Send + Sync;
    async fn authenticate(
        &self,
        credential: &str,
    ) -> Result<Self::Identity, DeliverableRuntimeRefusal>;
    fn requester<'a>(&self, identity: &'a Self::Identity) -> DeliverableRuntimeRequester<'a>;

    // formal: blocked — The default delegates equality of the host's opaque identity type.
    fn matches_readback(&self, first: &Self::Identity, second: &Self::Identity) -> bool {
        first == second
    }
}

impl<P: DeliverablePorts> AnswerDeliverableService<P> {
    // formal: blocked — Runtime authentication and lineage reads are awaited. runtime_deliverable_route selects the allowed path before authentication. deliverable_runtime_authority compares retained keys before reading the resource.
    pub async fn describe_for_agent<A: DeliverableRuntimeAuth + ?Sized>(
        &self,
        auth: &A,
        capability: &str,
        resource: DeliverableResource,
    ) -> Result<DeliverableDescription, Error<P>> {
        let resource = match resource {
            DeliverableResource::LiveFile { path } => RuntimeDeliverable::File(path),
            DeliverableResource::AgentArtifact { id } => RuntimeDeliverable::Artifact(id),
            DeliverableResource::Document { .. } => RuntimeDeliverable::Document,
        };
        let route = runtime_deliverable_route(resource).ok_or(DeliverableError::Invalid)?;
        let identity = auth
            .authenticate(capability)
            .await
            .map_err(authority_error::<P>)?;
        let requester = auth.requester(&identity);
        let caller = Caller::new(
            requester.owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let lineage = self
            .reads
            .lineage(&caller, requester.agent_id)
            .await
            .map_err(DeliverableError::Answer)?;
        let lineage = self.reads.runtime_lineage(&lineage);
        if !deliverable_runtime_authority(requester.identity, lineage.identity) {
            return Err(DeliverableError::NotFound);
        }
        let access = DeliverableAccess {
            caller: &caller,
            context: None,
            credential: None,
            document_token: None,
        };
        let result = match route {
            RuntimeDeliverableRoute::File(path) => {
                Box::pin(self.describe_agent_file(
                    &access,
                    requester.agent_id,
                    lineage.worktree_path,
                    &path,
                ))
                .await?
            }
            RuntimeDeliverableRoute::Artifact(id) => {
                let resource = DeliverableResource::AgentArtifact { id };
                Box::pin(self.describe(&access, requester.agent_id, resource)).await?
            }
        };
        let refreshed = auth
            .authenticate(capability)
            .await
            .map_err(authority_error::<P>)?;
        if !auth.matches_readback(&identity, &refreshed) {
            return Err(DeliverableError::NotFound);
        }
        Ok(result)
    }
}

impl<P: DeliverablePorts> AnswerDeliverableService<P> {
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
        access: &DeliverableAccess<'_, Context<P>>,
        agent: &AgentId,
        worktree_path: &str,
        path: &str,
    ) -> Result<DeliverableDescription, Error<P>> {
        let sandbox_home = P::sandbox_home();
        let live = |path: String| DeliverableResource::LiveFile { path };
        let relative = match deliverable_path_route(path.as_bytes(), sandbox_home.as_bytes()) {
            DeliverablePathRoute::RefuseRoot => {
                return Err(DeliverableError::File(P::invalid_file_path()));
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
            deliverable_home_offset(worktree_path.as_bytes(), sandbox_home.as_bytes())
        else {
            return first;
        };
        let prefix = &worktree_path[offset..];
        let not_found = matches!(&first, Err(DeliverableError::File(error))
            if P::file_failure(error) == ObservedDeliverableFailure::FileMissing);
        if deliverable_fallback(relative.as_bytes(), Some(prefix.as_bytes()), not_found) {
            Box::pin(self.describe(access, agent, live(format!("{prefix}/{relative}")))).await
        } else {
            first
        }
    }
}

fn authority_error<P: DeliverablePorts>(error: DeliverableRuntimeRefusal) -> Error<P> {
    match error {
        DeliverableRuntimeRefusal::Unavailable => DeliverableError::Unavailable,
        DeliverableRuntimeRefusal::NotFound => DeliverableError::NotFound,
    }
}
