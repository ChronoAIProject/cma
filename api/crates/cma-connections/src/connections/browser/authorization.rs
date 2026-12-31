use axum::{
    extract::{FromRequest, Query, Request},
    http::HeaderMap,
    Form,
};
use layer2_core::Capability;
use std::collections::BTreeSet;

use cma_auth::auth::service_authorization::{self, KeyReader, OwnerLink, RecoveryError};

use super::*;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AuthorizationRequest {
    target: ConnectionTarget,
    return_to: String,
    purpose: Option<AuthorizationPurpose>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyRequest {
    target: ConnectionTarget,
    purpose: Option<AuthorizationPurpose>,
    // Accepted for compatibility with browser payloads. Never a link destination.
    #[serde(rename = "return_to")]
    _return_to: Option<String>,
    owner_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum AuthorizationPurpose {
    SkillCatalog,
}

/// Resolve the services after the caller's own right to ask was checked.
// formal: core — Use the exact session subject and target capability to grant the scoped service lookup. | rules::browser_consent_grant
async fn services(
    state: &BrowserConnections,
    caller: &Caller,
    session_owner: Option<&str>,
    target: &ConnectionTarget,
    catalog: bool,
    owner_link: bool,
) -> Result<BTreeSet<ServiceId>, Response> {
    let Some(grant) = crate::rules::browser_consent_grant(
        session_owner,
        caller.subject.as_str(),
        catalog,
        matches!(target, ConnectionTarget::Agent { .. }),
        caller.authorization.allows(Capability::UseOwnSandboxes),
    ) else {
        return Err(if owner_link {
            RecoveryError::Forbidden.owner_action()
        } else {
            RecoveryError::Forbidden.into_response()
        });
    };
    let guidance = "Ask the owner to check the selected target and their access in CMA, then request a new link.";
    let services = state
        .targets
        .services(caller, target)
        .await
        .map_err(|error| error.response(owner_link.then_some(guidance)))?;
    // The target above proves ownership of the Agent and its Sandbox.
    Ok(consent_service_ids(grant, &services))
}

// formal: core — Classify the original Content-Type bytes for owner confirmation. | rules::browser_form_content_type
fn is_form(headers: &HeaderMap) -> bool {
    crate::rules::browser_form_content_type(headers.get(header::CONTENT_TYPE).map(|value| value.as_bytes()))
}

// formal: blocked — The auth service_authorization port and async ConnectionTargets::services supply the authenticated subjects and resolved services to browser_consent_grant and browser_consent_services before provider initiation. | consent_checks_exact_owner_and_catalog_capability_before_target_reads
pub(super) async fn start<A>(
    State(state): State<Arc<BrowserConnections>>,
    Extension(auth): Extension<Arc<AuthState>>,
    caller: A,
    reader: Option<Extension<KeyReader>>,
    request: Request,
) -> Result<Response, Response>
where
    A: Into<ConsentCaller>,
{
    let resource = caller.into();
    let headers = request.headers().clone();
    if let Some(Extension(reader)) = reader {
        return for_key(&state, &auth, &resource.caller, &reader, &headers, request).await;
    }
    if request.uri().query().is_some() && is_form(&headers) {
        service_authorization::start_allowed(&auth, &headers, resource.credential_source)
            .map_err(RecoveryError::owner_action)?;
        let Query(link) = Query::<OwnerLink>::try_from_uri(request.uri())
            .map_err(|_| RecoveryError::Invalid.owner_action())?;
        let Form(confirmation) = Form::<Confirmation>::from_request(request, &())
            .await
            .map_err(|_| RecoveryError::Invalid.owner_action())?;
        let confirm = Some(confirmation.confirm);
        return review(&state, &auth, resource, headers, link, confirm).await;
    }

    let Json(input) = Json::<AuthorizationRequest>::from_request(request, &())
        .await
        .map_err(IntoResponse::into_response)?;
    service_authorization::start_allowed(&auth, &headers, resource.credential_source)
        .map_err(IntoResponse::into_response)?;
    let ConsentCaller {
        caller,
        session_owner,
        ..
    } = resource;
    let required = services(
        &state,
        &caller,
        session_owner.as_ref().map(SubjectId::as_str),
        &input.target,
        input.purpose.is_some(),
        false,
    )
    .await?;
    service_authorization::begin(
        &auth,
        &headers,
        &caller.subject,
        required,
        &input.return_to,
        None,
    )
    .await
    .map_err(IntoResponse::into_response)
}

/// A key learns the state and receives a link for the owner. It starts nothing.
// formal: core — Use the checked owner link and return it only when the proved reread agrees with the original service scope. | rules::same_ordered_services
async fn for_key(
    state: &BrowserConnections,
    auth: &AuthState,
    caller: &Caller,
    reader: &KeyReader,
    headers: &HeaderMap,
    request: Request,
) -> Result<Response, Response> {
    if !auth.service_authorization_enabled() {
        return Err(RecoveryError::Disabled.owner_action());
    }
    reader.check(caller).map_err(RecoveryError::owner_action)?;
    let Json(input) = Json::<KeyRequest>::from_request(request, &())
        .await
        .map_err(|_| RecoveryError::Invalid.owner_action())?;
    let catalog = input.purpose.is_some();
    // The reader above holds the owner's verified account, not a session.
    let owner = Some(caller.subject.as_str());
    let required = services(state, caller, owner, &input.target, catalog, true).await?;
    let target =
        serde_json::to_string(&input.target).map_err(|_| RecoveryError::Invalid.owner_action())?;
    let response = OwnerLink::new(target, catalog)
        .for_key(
            auth,
            reader,
            headers,
            caller,
            &required,
            input.owner_url.as_deref(),
        )
        .await
        .map_err(RecoveryError::owner_action)?;
    let refreshed = services(state, caller, owner, &input.target, catalog, true).await?;
    if !same_consent_scope(&required, &refreshed) {
        return Err(RecoveryError::Changed.owner_action());
    }
    Ok(response)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    confirm: String,
}

// formal: core — Apply the owner-page plan to the actual caller and query extraction outcomes. | rules::browser_owner_page
pub(super) async fn page<A>(
    State(state): State<Arc<BrowserConnections>>,
    Extension(auth): Extension<Arc<AuthState>>,
    caller: Result<A, A::Rejection>,
    headers: HeaderMap,
    query: Result<Query<OwnerLink>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, Response>
where
    A: FromRequestParts<Arc<BrowserConnections>> + Into<ConsentCaller>,
{
    use crate::rules::{browser_owner_page, BrowserOwnerPage};
    match browser_owner_page(auth.service_authorization_enabled(), caller, query) {
        BrowserOwnerPage::Disabled => Err(RecoveryError::Disabled.owner_action()),
        BrowserOwnerPage::SignIn => Ok(OwnerLink::sign_in()),
        BrowserOwnerPage::Invalid(_) => Err(RecoveryError::Invalid.owner_action()),
        BrowserOwnerPage::Review {
            caller,
            query: Query(link),
        } => review(&state, &auth, caller.into(), headers, link, None).await,
    }
}

// formal: core — Require the exact retained owner before reviewing and recheck the same service scope before sending the response. | rules::retained_consent_owner
async fn review(
    state: &BrowserConnections,
    auth: &AuthState,
    resource: ConsentCaller,
    headers: HeaderMap,
    link: OwnerLink,
    confirm: Option<String>,
) -> Result<Response, Response> {
    let caller = &resource.caller;
    if !auth.service_authorization_enabled() {
        return Err(RecoveryError::Disabled.owner_action());
    }
    let credential = crate::rules::retained_consent_owner(
        headers.contains_key(header::AUTHORIZATION),
        matches!(resource.credential_source, CredentialSource::Retained),
        resource.session_owner.as_ref().map(SubjectId::as_str),
        caller.subject.as_str(),
        caller.authorization.allows(Capability::UseOwnSandboxes),
        resource.credential.as_ref(),
    )
    .ok_or_else(|| RecoveryError::Forbidden.owner_action())?;
    let (target, catalog) = link.selection().map_err(RecoveryError::owner_action)?;
    let target: ConnectionTarget =
        serde_json::from_str(target).map_err(|_| RecoveryError::Invalid.owner_action())?;
    let owner = resource.session_owner.as_ref().map(SubjectId::as_str);
    let required = services(state, caller, owner, &target, catalog, true).await?;
    let return_to = match &target {
        ConnectionTarget::Agent { id } => format!("/agents/{id}"),
        ConnectionTarget::Sandbox { id } => format!("/sandboxes/{id}"),
        _ => "/agent-manager".into(),
    };
    let response = link
        .for_browser(
            auth,
            &headers,
            caller,
            required.clone(),
            credential.value(),
            &return_to,
            confirm.as_deref(),
        )
        .await
        .map_err(RecoveryError::owner_action)?;
    // The provider reads take time. A target that changed meanwhile gets neither the page
    // nor the redirect. An attempt stored for it expires unused, its state was never sent.
    let refreshed = services(state, caller, owner, &target, catalog, true).await?;
    if !same_consent_scope(&required, &refreshed) {
        return Err(RecoveryError::Changed.owner_action());
    }
    Ok(response)
}

// formal: core — Borrow both service sets in their original sorted order and compare the actual IDs. | rules::same_ordered_services
fn same_consent_scope(required: &BTreeSet<ServiceId>, refreshed: &BTreeSet<ServiceId>) -> bool {
    let required = required.iter().map(ServiceId::as_str).collect::<Vec<_>>();
    let refreshed = refreshed.iter().map(ServiceId::as_str).collect::<Vec<_>>();
    crate::rules::same_ordered_services(&required, &refreshed)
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
