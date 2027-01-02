//! Read only the selected resource and pass a resolved new key to the issuer.
use axum::response::Response;
use cma_auth::{
    auth::{keys::KeyIssuer, middleware, AuthState},
    consent_targets::{
        target_action, ProfileFacts, SandboxFacts, Selection, TargetAction, TargetPoint,
    },
};
use layer1_public::rest::{
    personal_services::{ServiceReview, Target},
    AgentLifecycleCreateRequest, AgentLifecycleProvisioningError as ProvisioningError,
};
use layer2_core::{
    profiles::{ProfileVisibility, SandboxProfileContent, SandboxProfileStore},
    sandbox::store::{AgentStore, SandboxStore, WorkspaceStore},
    SandboxId, SandboxProfileId, ServiceId, SubjectId, WorkspaceId,
};
use std::sync::Arc;

type Inline = fn(
    &AgentLifecycleCreateRequest,
    SandboxProfileContent,
    &[ServiceId],
    bool,
    bool,
) -> Result<Vec<ServiceId>, ProvisioningError>;

pub(super) struct Reader<S> {
    pub(super) auth: Arc<AuthState>,
    pub(super) issuer: Option<Arc<KeyIssuer>>,
    pub(super) profiles: Arc<dyn SandboxProfileStore>,
    pub(super) model: Arc<S>,
    pub(super) defaults: SandboxProfileContent,
    pub(super) baseline: Vec<ServiceId>,
    pub(super) public_choice: bool,
    pub(super) inline: Inline,
}

impl<S: AgentStore + SandboxStore + WorkspaceStore> Reader<S> {
    // formal: blocked — Read the profile before its exact revision and stop if the profile is unavailable or hidden. | async, MongoDB | Decided by consent_targets::target_action. | auth::person_access::tests::target_tests::profile_resolution_precedes_the_issuer
    async fn profile(
        &self,
        owner: &SubjectId,
        id: &str,
        revision: u32,
    ) -> Result<Option<Vec<ServiceId>>, ProvisioningError> {
        let id = SandboxProfileId(id.to_owned());
        let profile = self.profiles.sandbox_profile(&id).await.ok().flatten();
        let action = target_action(TargetPoint::Profile {
            requested: revision,
            row: profile.as_ref().map(|p| ProfileFacts {
                exact: p.id == id,
                owned: p.owner == *owner,
                retired: p.retired_at.is_some(),
                public: p.visibility == ProfileVisibility::Public,
            }),
        });
        match (action, profile) {
            (TargetAction::Skip, _) => return Ok(None),
            (TargetAction::ReadRevision, Some(_)) => {}
            _ => return Err(ProvisioningError::Unavailable),
        }
        let row = self
            .profiles
            .sandbox_profile_revision(&id, revision)
            .await
            .ok()
            .flatten();
        let action = target_action(TargetPoint::Revision {
            requested: revision,
            row: row.as_ref().map(|r| (r.profile_id == id, r.revision)),
        });
        match (action, row) {
            (TargetAction::Skip, _) => Ok(None),
            (TargetAction::Credentials, Some(row)) => {
                Ok(Some(row.content.credential_services(&self.baseline)))
            }
            _ => Err(ProvisioningError::Unavailable),
        }
    }

    // formal: blocked — Read the selected Sandbox before returning the managed services visible to its owner. | async, MongoDB | Decided by consent_targets::target_action and consent_targets::key_scope. | auth::person_access::tests::target_tests::owned_parents_resolve_the_sandbox_before_adding_creation_defaults
    async fn current(&self, owner: &SubjectId, id: SandboxId) -> Option<Vec<ServiceId>> {
        let sandbox = self.model.get_sandbox(&id).await.ok().flatten();
        let action = target_action(TargetPoint::Sandbox {
            row: sandbox.as_ref().map(|s| SandboxFacts {
                exact: s.id == id,
                owned: s.owner == *owner,
                retired: s.retired_at.is_some(),
                managed: s.credential.source.is_managed(),
            }),
        });
        match (action, sandbox) {
            (TargetAction::Reaches, Some(sandbox)) => {
                Some(crate::sandbox::credential_key_scope(&sandbox).services)
            }
            _ => None,
        }
    }

    // formal: blocked — Read only the selected target and follow a visible parent before loading its Sandbox. | async, MongoDB | Decided by consent_targets::target_action and consent_targets::inline_scope. | auth::person_access::tests::target_tests::owned_parents_resolve_the_sandbox_before_adding_creation_defaults
    async fn resolve(
        &self,
        owner: &SubjectId,
        target: Target<'_>,
        review: bool,
    ) -> Result<(TargetAction, Option<Vec<ServiceId>>), ProvisioningError> {
        use TargetAction::*;
        let selection = match &target {
            Target::Create(request) => Selection::Create {
                sandbox: request.sandbox_id.is_some(),
                workspace: request.workspace_id.is_some(),
            },
            Target::Sandbox(..) => Selection::Profile,
            Target::Message(_) => Selection::Message,
        };
        let action = target_action(TargetPoint::Select {
            review,
            target: selection,
        });
        let services = match (action, target) {
            (Skip, _) => None,
            (Inline { pin }, Target::Create(request)) => match (self.inline)(
                request,
                self.defaults.clone(),
                &self.baseline,
                self.public_choice,
                pin,
            ) {
                Ok(services) => Some(services),
                Err(ProvisioningError::Invalid(_)) => None,
                Err(error) => return Err(error),
            },
            (ReadProfile, Target::Sandbox(id, revision)) => {
                self.profile(owner, id, revision).await?
            }
            (ReadSandbox, Target::Create(request)) => {
                let id = request
                    .sandbox_id
                    .clone()
                    .ok_or(ProvisioningError::Unavailable)?;
                self.current(owner, SandboxId(id)).await
            }
            (ReadWorkspace, Target::Create(request)) => {
                let id = WorkspaceId(
                    request
                        .workspace_id
                        .clone()
                        .ok_or(ProvisioningError::Unavailable)?,
                );
                let row = self.model.get_workspace(&id).await.ok().flatten();
                self.parent_services(owner, row.map(|r| (r.id == id, r.owner, r.sandbox_id)))
                    .await
            }
            (ReadAgent, Target::Message(id)) => {
                let row = self.model.get_agent(id).await.ok().flatten();
                self.parent_services(owner, row.map(|r| (r.id == *id, r.owner, r.sandbox_id)))
                    .await
            }
            _ => return Err(ProvisioningError::Unavailable),
        };
        let action = target_action(TargetPoint::Resolved {
            review,
            target: selection,
            found: services.is_some(),
        });
        Ok((action, services))
    }

    // formal: blocked — Check the returned parent before reading its Sandbox and stop on an ownership mismatch. | async, MongoDB | Decided by consent_targets::target_action. | auth::person_access::tests::target_tests::owned_parents_resolve_the_sandbox_before_adding_creation_defaults
    async fn parent_services(
        &self,
        owner: &SubjectId,
        row: Option<(bool, SubjectId, SandboxId)>,
    ) -> Option<Vec<ServiceId>> {
        let action = target_action(TargetPoint::Parent {
            row: row
                .as_ref()
                .map(|(exact, subject, _)| (*exact, subject == owner)),
        });
        match (action, row) {
            (TargetAction::ReadSandbox, Some((_, _, id))) => self.current(owner, id).await,
            _ => None,
        }
    }
}

#[async_trait::async_trait]
impl<S: AgentStore + SandboxStore + WorkspaceStore> ServiceReview for Reader<S> {
    // formal: blocked — Resolve visible services before appending creation defaults and leave messages unchanged. | async, MongoDB | Decided by consent_targets::target_action. | auth::person_access::tests::target_tests::owned_parents_resolve_the_sandbox_before_adding_creation_defaults
    async fn slugs(&self, owner: &SubjectId, target: Target<'_>) -> Option<Vec<ServiceId>> {
        match self.resolve(owner, target, false).await {
            Ok((TargetAction::AsIs, services)) => services,
            Ok((TargetAction::AppendDefaults, Some(mut services))) => {
                services.extend(self.defaults.credential_services(&self.baseline));
                Some(services)
            }
            _ => None,
        }
    }

    // formal: blocked — Resolve the creation target before listing connections and return the first refusal. | async, HTTP | Decided by consent_targets::target_action and access_consent::review_services. | auth::person_access::tests::target_tests::profile_resolution_precedes_the_issuer
    async fn refusal(&self, owner: &SubjectId, target: Target<'_>) -> Option<Response> {
        let Some(issuer) = &self.issuer else {
            return Some(middleware::identity_failure());
        };
        match self.resolve(owner, target, true).await {
            Ok((TargetAction::Skip, None)) => None,
            Ok((TargetAction::Review, Some(services))) => {
                self.auth
                    .review_handle_services(owner, issuer, &services)
                    .await
            }
            _ => Some(middleware::identity_failure()),
        }
    }
}
