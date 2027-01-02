//! Resolve the service IDs for a verified owner's selected creation or message.
use super::{credentials::ManagedCredentialAuthority, profiles, AuthState, Config, MongoStores};
use axum::{response::Response, Extension, Router};
use cma_auth::{auth::keys::KeyIssuer, person_access::Operation};
use layer1_public::rest::{
    personal_services::{ServiceReview, Target},
    AgentLifecycleCreateRequest,
};
use layer2_core::{
    profiles::{store::SandboxProfileStore, ProfileVisibility, SandboxProfileContent},
    sandbox::store::{AgentStore, SandboxStore, WorkspaceStore},
    SandboxId, SandboxProfileId, ServiceId, SubjectId, WorkspaceId,
};
use std::sync::Arc;

struct Reader {
    auth: Arc<AuthState>,
    issuer: Arc<KeyIssuer>,
    stores: Arc<MongoStores>,
    defaults: SandboxProfileContent,
    baseline: Vec<ServiceId>,
    public_choice: bool,
}

// formal: no decision — Install the provider-backed projection on the resource routes.
pub(super) fn routes(
    routes: Router,
    config: &Config,
    stores: &Arc<MongoStores>,
    auth: &Arc<AuthState>,
    authority: &Option<ManagedCredentialAuthority>,
) -> Router {
    let Some(authority) = authority else {
        return routes;
    };
    let review: Arc<dyn ServiceReview> = Arc::new(Reader {
        auth: auth.clone(),
        issuer: authority.issuer.clone(),
        stores: stores.clone(),
        defaults: profiles::default_spec(config).sandbox_content(),
        baseline: config.baseline_services.clone(),
        public_choice: config.features.github_repository_preflight
            && config.public_repository_snapshot_enabled,
    });
    routes.layer(Extension(review))
}

// formal: no decision — Project only the services known before repository preflight, with the same inline scopes as creation.
fn inline(
    request: &AgentLifecycleCreateRequest,
    mut profile: SandboxProfileContent,
    baseline: &[ServiceId],
    public_choice: bool,
    pin: bool,
) -> Option<Vec<ServiceId>> {
    use crate::store::LifecycleBehavior;
    let repository = request.repository.as_ref();
    let behavior = if public_choice
        && repository.is_some_and(|repo| repo.operation.is_none() && repo.connection_id.is_none())
    {
        LifecycleBehavior::PublicRepository
    } else {
        LifecycleBehavior::PromptRepository
    };
    profile.service_scopes =
        crate::agent_lifecycle::inline_service_scopes(request, behavior).ok()?;
    let mut services = profile.credential_services(baseline);
    if let Some(connection) = repository
        .filter(|_| pin)
        .and_then(|repo| repo.connection_id.as_ref())
    {
        if let Some(service) = services.iter_mut().find(|id| id.as_str() == "api-github") {
            *service = ServiceId::new(connection.clone());
        }
    }
    Some(services)
}

impl Reader {
    // formal: no decision — Read the exact private or public profile revision named by the request.
    async fn profile(&self, owner: &SubjectId, id: &str, revision: u32) -> Option<Vec<ServiceId>> {
        let id = SandboxProfileId(id.to_owned());
        let profiles = &self.stores.sandbox_profiles;
        let profile = profiles.sandbox_profile(&id).await.ok()??;
        if profile.id != id
            || revision == 0
            || profile.retired_at.is_some()
            || (profile.owner != *owner && profile.visibility != ProfileVisibility::Public)
        {
            return None;
        }
        let row = profiles
            .sandbox_profile_revision(&id, revision)
            .await
            .ok()??;
        if row.profile_id != id || row.revision != revision {
            return None;
        }
        Some(row.content.credential_services(&self.baseline))
    }

    // formal: no decision — Project only the target owner's managed Sandbox services and pinned connection.
    async fn current(&self, owner: &SubjectId, id: SandboxId, pin: bool) -> Option<Vec<ServiceId>> {
        let sandbox = self.stores.sandbox_model.get_sandbox(&id).await.ok()??;
        if sandbox.id != id
            || sandbox.owner != *owner
            || sandbox.retired_at.is_some()
            || !sandbox.credential.source.is_managed()
        {
            return None;
        }
        if !pin {
            return Some(sandbox.credential.effective_reaches());
        }
        Some(
            crate::sandbox::effective_credential_services(&sandbox)
                .into_iter()
                .collect(),
        )
    }
    // formal: no decision — Read the requested service names or their pinned connections from the same verified target.
    async fn requirements(
        &self,
        owner: &SubjectId,
        target: Target<'_>,
        pin: bool,
    ) -> Option<(Operation, Vec<ServiceId>)> {
        let model = &self.stores.sandbox_model;
        Some(match target {
            Target::Create(request) => {
                let services = match (&request.sandbox_id, &request.workspace_id) {
                    (None, None) => inline(
                        request,
                        self.defaults.clone(),
                        &self.baseline,
                        self.public_choice,
                        pin,
                    )?,
                    (Some(id), None) => self.current(owner, SandboxId(id.clone()), pin).await?,
                    (None, Some(id)) => {
                        let id = WorkspaceId(id.clone());
                        let row = model.get_workspace(&id).await.ok()??;
                        if row.owner != *owner || row.id != id {
                            return None;
                        }
                        self.current(owner, row.sandbox_id, pin).await?
                    }
                    _ => return None,
                };
                (Operation::Create, services)
            }
            Target::Sandbox(id, revision) => {
                (Operation::Create, self.profile(owner, id, revision).await?)
            }
            Target::Message(id) => {
                let row = model.get_agent(id).await.ok()??;
                if row.owner != *owner || row.id != *id {
                    return None;
                }
                (
                    Operation::Message,
                    self.current(owner, row.sandbox_id, pin).await?,
                )
            }
        })
    }
}

#[async_trait::async_trait]
impl ServiceReview for Reader {
    // formal: no decision — Add default Agent requirements to the services of the selected creation.
    async fn slugs(&self, owner: &SubjectId, target: Target<'_>) -> Option<Vec<ServiceId>> {
        let (operation, mut services) = self.requirements(owner, target, false).await?;
        if operation == Operation::Create {
            services.extend(self.defaults.credential_services(&self.baseline));
        }
        Some(services)
    }

    // formal: core — Review the current handle against the selected target's exact connections. | person_access::service_answer
    async fn refusal(&self, owner: &SubjectId, target: Target<'_>) -> Option<Response> {
        let (operation, services) = self.requirements(owner, target, true).await?;
        self.auth
            .review_handle_services(owner, &self.issuer, &services, operation)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn quota_matches_the_inline_default_and_preflight_preserves_the_selected_connection() {
        let profile = crate::store::DefaultProfileSpec {
            cpu_millis: 1000,
            memory_mib: 2048,
            agent_model: "model".into(),
            agent_effort: layer2_core::profiles::ThinkingEffort::High,
        }
        .sandbox_content();
        let baseline = ["extra", "extra", "api-ornn"].map(ServiceId::new);
        let mut request: AgentLifecycleCreateRequest =
            serde_json::from_value(json!({"name":"Agent"})).unwrap();
        let expected = profile.credential_services(&baseline);
        assert_eq!(
            inline(&request, profile.clone(), &baseline, false, true).unwrap(),
            expected
        );
        request.initial_message = Some("Read the project".into());
        request.repository = Some(
            serde_json::from_value(json!({"url":"https://github.com/example/project"})).unwrap(),
        );
        assert_eq!(
            inline(&request, profile.clone(), &baseline, true, true).unwrap(),
            expected
        );
        assert!(inline(&request, profile.clone(), &baseline, false, true)
            .unwrap()
            .contains(&ServiceId::new("api-github")));
        request.repository.as_mut().unwrap().connection_id = Some("chosen".into());
        let pinned = inline(&request, profile, &baseline, true, true).unwrap();
        assert!(pinned.contains(&ServiceId::new("chosen")));
        assert!(!pinned.contains(&ServiceId::new("api-github")));
    }
}
