//! Read only the selected resource and pass a resolved new key to the issuer.
use axum::response::Response;
use cma_auth::{
    auth::{keys::KeyIssuer, AuthState},
    consent_targets::{
        target_action, ProfileFacts, SandboxFacts, Selection, TargetAction, TargetPoint,
    },
};
use layer1_public::rest::{
    personal_services::{ServiceReview, Target},
    AgentLifecycleCreateRequest,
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
) -> Option<Vec<ServiceId>>;

pub(super) struct Reader<S> {
    pub(super) auth: Arc<AuthState>,
    pub(super) issuer: Arc<KeyIssuer>,
    pub(super) profiles: Arc<dyn SandboxProfileStore>,
    pub(super) model: Arc<S>,
    pub(super) defaults: SandboxProfileContent,
    pub(super) baseline: Vec<ServiceId>,
    pub(super) public_choice: bool,
    pub(super) inline: Inline,
}

impl<S: AgentStore + SandboxStore + WorkspaceStore> Reader<S> {
    // Read order is recorded by profile_resolution_precedes_the_issuer.
    // formal: core — Require a visible active profile before reading its exact positive revision. | consent_targets::target_action
    async fn profile(&self, owner: &SubjectId, id: &str, revision: u32) -> Option<Vec<ServiceId>> {
        let id = SandboxProfileId(id.to_owned());
        let profile = self.profiles.sandbox_profile(&id).await.ok().flatten();
        let action = target_action(TargetPoint::Profile {
            requested: revision,
            row: profile.map(|p| ProfileFacts {
                exact: p.id == id,
                owned: p.owner == *owner,
                retired: p.retired_at.is_some(),
                public: p.visibility == ProfileVisibility::Public,
            }),
        });
        if action != TargetAction::ReadRevision {
            return None;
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
        if action != TargetAction::Credentials {
            return None;
        }
        Some(
            row.expect("exact revision")
                .content
                .credential_services(&self.baseline),
        )
    }

    // Lookup order is exercised by owned_parents_resolve_the_sandbox_before_adding_creation_defaults.
    // formal: core — Project the effective services only for the owner's active managed Sandbox. | consent_targets::target_action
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
        if action != TargetAction::Reaches {
            return None;
        }
        Some(
            sandbox
                .expect("managed Sandbox")
                .credential
                .effective_reaches(),
        )
    }

    // Read order is recorded by profile_resolution_precedes_the_issuer.
    // formal: core — Follow only the selected lookup and require the exact owned parent before reading a Sandbox. | consent_targets::target_action
    async fn resolve(
        &self,
        owner: &SubjectId,
        target: Target<'_>,
        review: bool,
    ) -> (TargetAction, Option<Vec<ServiceId>>) {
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
            (Inline { pin }, Target::Create(request)) => (self.inline)(
                request,
                self.defaults.clone(),
                &self.baseline,
                self.public_choice,
                pin,
            ),
            (ReadProfile, Target::Sandbox(id, revision)) => self.profile(owner, id, revision).await,
            (ReadSandbox, Target::Create(request)) => {
                let id = request.sandbox_id.clone().expect("selected Sandbox");
                self.current(owner, SandboxId(id)).await
            }
            (ReadWorkspace, Target::Create(request)) => {
                let id = WorkspaceId(request.workspace_id.clone().expect("selected Workspace"));
                let row = self.model.get_workspace(&id).await.ok().flatten();
                self.parent_services(owner, row.map(|r| (r.id == id, r.owner, r.sandbox_id)))
                    .await
            }
            (ReadAgent, Target::Message(id)) => {
                let row = self.model.get_agent(id).await.ok().flatten();
                self.parent_services(owner, row.map(|r| (r.id == *id, r.owner, r.sandbox_id)))
                    .await
            }
            _ => unreachable!("target lookup"),
        };
        let action = target_action(TargetPoint::Resolved {
            review,
            target: selection,
            found: services.is_some(),
        });
        (action, services)
    }

    // Lookup order is exercised by owned_parents_resolve_the_sandbox_before_adding_creation_defaults.
    // formal: core — The Agent and Workspace paths require the same exact identity and ownership. | consent_targets::target_action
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
        if action != TargetAction::ReadSandbox {
            return None;
        }
        self.current(owner, row.expect("selected parent").2).await
    }
}

#[async_trait::async_trait]
impl<S: AgentStore + SandboxStore + WorkspaceStore> ServiceReview for Reader<S> {
    // Read order is recorded by profile_resolution_precedes_the_issuer.
    // formal: core — Append initial defaults after resolving creation services. Leave messages unchanged. | consent_targets::target_action
    async fn slugs(&self, owner: &SubjectId, target: Target<'_>) -> Option<Vec<ServiceId>> {
        let (action, services) = self.resolve(owner, target, false).await;
        match action {
            TargetAction::Skip => None,
            TargetAction::AsIs => services,
            TargetAction::AppendDefaults => {
                let mut services = services.expect("resolved creation");
                services.extend(self.defaults.credential_services(&self.baseline));
                Some(services)
            }
            _ => unreachable!("initial consent"),
        }
    }

    // Read order is recorded by profile_resolution_precedes_the_issuer.
    // formal: core — Only a resolved creation can ask for service review with a new key. | consent_targets::target_action
    async fn refusal(&self, owner: &SubjectId, target: Target<'_>) -> Option<Response> {
        let (action, services) = self.resolve(owner, target, true).await;
        if action != TargetAction::Review {
            return None;
        }
        let services = services.expect("resolved new key");
        self.auth
            .review_handle_services(owner, &self.issuer, &services)
            .await
    }
}
