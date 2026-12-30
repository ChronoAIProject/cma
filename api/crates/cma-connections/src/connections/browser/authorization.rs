use axum::http::HeaderMap;
use layer2_core::Capability;
use std::collections::BTreeSet;

use cma_auth::auth::service_authorization;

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

// formal: blocked — The auth service_authorization port and async ConnectionTargets::services supply the authenticated subjects and resolved services to browser_consent_grant and browser_consent_services before provider initiation. | consent_checks_exact_owner_and_catalog_capability_before_target_reads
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
    let catalog = request.purpose.is_some();
    let Some(grant) = crate::rules::browser_consent_grant(
        session_owner.as_ref().map(SubjectId::as_str),
        caller.subject.as_str(),
        catalog,
        matches!(&request.target, ConnectionTarget::Agent { .. }),
        caller.authorization.allows(Capability::UseOwnSandboxes),
    ) else {
        return service_authorization::RecoveryError::Forbidden.into_response();
    };
    let services = match state.targets.services(&caller, &request.target).await {
        Ok(services) => services,
        Err(error) => return error.into_response(),
    };
    // The target above proves ownership of the Agent and its Sandbox.
    let services = consent_service_ids(grant, &services);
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

// formal: blocked — The resolved Vec is borrowed as a complete service slice, and BTreeSet collects the exact proved browser_consent_services output. | consent_dispatch_keeps_exact_resolved_ids
fn consent_service_ids(
    grant: crate::rules::ConsentGrant,
    services: &[ServiceId],
) -> BTreeSet<ServiceId> {
    let resolved = services.iter().map(ServiceId::as_str).collect::<Vec<_>>();
    crate::rules::browser_consent_services(grant, &resolved)
        .into_iter()
        .map(ServiceId::new)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::ConsentGrant;

    #[test]
    fn consent_dispatch_keeps_exact_resolved_ids() {
        let selector = ["api-a", "cma:codex-subscription", "api-z"].map(ServiceId::new);
        assert_eq!(
            consent_service_ids(ConsentGrant::Only("ornn-api"), &selector),
            BTreeSet::from([ServiceId::new("ornn-api")]),
        );
        assert_eq!(
            consent_service_ids(
                ConsentGrant::ResolvedExcept("cma:codex-subscription"),
                &selector
            ),
            BTreeSet::from(["api-a", "api-z"].map(ServiceId::new)),
        );
    }
}
