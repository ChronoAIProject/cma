//! Resolve the service IDs for a verified owner's selected creation or message.
use super::{credentials::ManagedCredentialAuthority, profiles, AuthState, Config, MongoStores};
use axum::{Extension, Router};
use cma_auth::consent_targets::{
    inline_scope, target_action, InlineStep, ScopeChange, TargetAction, TargetPoint,
};
use layer1_public::rest::{
    personal_services::ServiceReview, AgentLifecycleCreateRequest, AgentLifecycleProvisioningError,
};
use layer2_core::{profiles::SandboxProfileContent, ServiceId};
use std::sync::Arc;

mod reader;
use reader::Reader;

// formal: blocked — Supply creation defaults and install service review with credential authority. | cross-crate call | cma-auth proves consent_targets::target_action. CMA passes authority availability and both public repository switches. | startup::recovery::tests::mongo::default_stack::composed_http_create_and_get_use_default_tokio_stack
pub(super) fn routes(
    routes: Router,
    config: &Config,
    stores: &Arc<MongoStores>,
    auth: &Arc<AuthState>,
    authority: &Option<ManagedCredentialAuthority>,
) -> Router {
    let defaults = profiles::default_spec(config).sandbox_content();
    let services = defaults.credential_services(&config.baseline_services);
    let routes = routes.layer(Extension(
        layer1_public::rest::personal_services::CreationServices(services),
    ));
    let action = target_action(TargetPoint::Install {
        authority: authority.is_some(),
        preflight: config.features.github_repository_preflight,
        snapshots: config.public_repository_snapshot_enabled,
    });
    let (issuer, public_choice) = match (action, authority) {
        (TargetAction::Skip, None) => return routes,
        (TargetAction::Install { public_choice }, Some(authority)) => {
            (Some(authority.issuer.clone()), public_choice)
        }
        _ => (None, false),
    };
    let review: Arc<dyn ServiceReview> = Arc::new(Reader {
        auth: auth.clone(),
        issuer,
        profiles: stores.sandbox_profiles.clone(),
        model: stores.sandbox_model.clone(),
        defaults,
        baseline: config.baseline_services.clone(),
        public_choice,
        inline,
    });
    routes.layer(Extension(review))
}

// formal: blocked — Choose the repository mode and pin the selected GitHub connection for a new key. | cross-crate call | cma-auth proves consent_targets::inline_scope. CMA passes the repository options, validated credential services and pin request. | composition::personal_services::tests::quota_matches_the_inline_default_and_preflight_preserves_the_selected_connection
fn inline(
    request: &AgentLifecycleCreateRequest,
    mut profile: SandboxProfileContent,
    baseline: &[ServiceId],
    public_choice: bool,
    pin: bool,
) -> Result<Vec<ServiceId>, AgentLifecycleProvisioningError> {
    use crate::store::LifecycleBehavior;
    let repository = request.repository.as_ref();
    let connection = repository.and_then(|repo| repo.connection_id.as_ref());
    let choice = inline_scope(InlineStep::Repository {
        public_choice,
        repository: repository.is_some(),
        operation: repository.and_then(|repo| repo.operation).is_some(),
        connection: connection.is_some(),
    });
    let behavior = match choice {
        ScopeChange::Public => LifecycleBehavior::PublicRepository,
        ScopeChange::Prompt => LifecycleBehavior::PromptRepository,
        _ => return Err(AgentLifecycleProvisioningError::Unavailable),
    };
    profile.service_scopes = crate::agent_lifecycle::inline_service_scopes(request, behavior)?;
    let mut services = profile.credential_services(baseline);
    let names: Vec<_> = services.iter().map(|id| id.as_str()).collect();
    let change = inline_scope(InlineStep::Credentials {
        services: &names,
        pin,
        connection: connection.is_some(),
    });
    match (change, connection) {
        (ScopeChange::Keep, _) => {}
        (ScopeChange::Pin { index }, Some(connection)) => {
            let service = services
                .get_mut(index)
                .ok_or(AgentLifecycleProvisioningError::Unavailable)?;
            *service = ServiceId::new(connection.clone());
        }
        _ => return Err(AgentLifecycleProvisioningError::Unavailable),
    }
    Ok(services)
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
