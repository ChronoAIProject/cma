use axum::http::HeaderMap;
use layer1_public::AuthenticatedResourceCaller;
use layer2_core::{account_deletion::OwnerSessionAuthority, Capability};

use cma_am_auth::auth::service_authorization;

use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AuthorizationRequest {
    target: ConnectionTarget,
    return_to: String,
    purpose: Option<AuthorizationPurpose>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum AuthorizationPurpose {
    SkillCatalog,
}

// formal: blocked — Check the caller before looking up a target and send the selected services into browser consent. Authentication and provider effects remain open. | consent_checks_exact_owner_and_catalog_capability_before_target_reads
pub(super) async fn start(
    State(state): State<Arc<BrowserConnections>>,
    Extension(auth): Extension<Arc<AuthState>>,
    AuthenticatedResourceCaller { context, .. }: AuthenticatedResourceCaller,
    authority: Option<Extension<OwnerSessionAuthority>>,
    headers: HeaderMap,
    Json(request): Json<AuthorizationRequest>,
) -> Response {
    if let Err(error) =
        service_authorization::start_allowed(&auth, &headers, context.credential_source)
    {
        return error.into_response();
    }
    use crate::rules::Consent;
    let catalog = request.purpose.is_some();
    let consent = crate::rules::consent(
        authority
            .is_some_and(|Extension(authority)| authority.subject() == &context.caller.subject),
        catalog,
        matches!(&request.target, ConnectionTarget::Agent { .. }),
        context
            .caller
            .authorization
            .allows(Capability::UseOwnSandboxes),
    );
    let catalog = match consent {
        Consent::Forbidden => {
            return service_authorization::RecoveryError::Forbidden.into_response()
        }
        Consent::SkillCatalog => true,
        Consent::SelectedServices => false,
    };
    let services = match state
        .targets
        .services(&context.caller, &request.target)
        .await
    {
        Ok(services) => services,
        Err(error) => return error.into_response(),
    };
    let services = if catalog {
        // The target above proves ownership of the Agent and its Sandbox.
        // Catalog consent is a browser grant for this single service.
        BTreeSet::from([ServiceId::new("ornn-api")])
    } else {
        services
            .into_iter()
            .filter(|service| service.as_str() != CODEX_SUBSCRIPTION_CONNECTION)
            .collect()
    };
    service_authorization::begin(
        &auth,
        &headers,
        &context.caller.subject,
        services,
        &request.return_to,
    )
    .await
    .into_response()
}
