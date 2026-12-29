use axum::http::HeaderMap;
use layer2_core::Capability;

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

// formal: blocked — The auth service_authorization port and async ConnectionTargets::services supply browser policy, target ownership and provider initiation for the checked grant. | consent_checks_exact_owner_and_catalog_capability_before_target_reads
pub(super) async fn start<A>(
    State(state): State<Arc<BrowserConnections>>,
    Extension(auth): Extension<Arc<AuthState>>,
    caller: A,
    headers: HeaderMap,
    Json(request): Json<AuthorizationRequest>,
) -> Response
where
    A: Into<ConsentCaller>,
{
    let ConsentCaller {
        caller,
        credential_source,
        session_owner,
    } = caller.into();
    if let Err(error) = service_authorization::start_allowed(&auth, &headers, credential_source) {
        return error.into_response();
    }
    use crate::rules::ConsentGrant;
    let catalog = request.purpose.is_some();
    let consent = crate::rules::consent(
        session_owner.as_ref() == Some(&caller.subject),
        catalog,
        matches!(&request.target, ConnectionTarget::Agent { .. }),
        caller.authorization.allows(Capability::UseOwnSandboxes),
    );
    let Some(grant) = crate::rules::consent_grant(consent) else {
        return service_authorization::RecoveryError::Forbidden.into_response();
    };
    let services = match state.targets.services(&caller, &request.target).await {
        Ok(services) => services,
        Err(error) => return error.into_response(),
    };
    let services = match grant {
        // The target above proves ownership of the Agent and its Sandbox.
        ConsentGrant::Only(service) => BTreeSet::from([ServiceId::new(service)]),
        ConsentGrant::ResolvedExcept(excluded) => services
            .into_iter()
            .filter(|service| crate::rules::scoped_consent_includes(service.as_str(), excluded))
            .collect(),
    };
    service_authorization::begin(
        &auth,
        &headers,
        &caller.subject,
        services,
        &request.return_to,
    )
    .await
    .into_response()
}
