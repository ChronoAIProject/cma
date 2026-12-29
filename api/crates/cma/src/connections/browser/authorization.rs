use axum::{
    extract::{FromRequest, Query, Request},
    http::HeaderMap,
    Form,
};
use layer1_public::AuthenticatedResourceCaller;
use layer2_core::{
    account_deletion::OwnerSessionAuthority, resource_access::CredentialSource, Capability,
};

use crate::auth::service_authorization::{self, KeyReader, OwnerLink, RecoveryError};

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

async fn services(
    state: &BrowserConnections,
    caller: &Caller,
    target: &ConnectionTarget,
    catalog: bool,
    owner_link: bool,
) -> Result<BTreeSet<ServiceId>, Response> {
    if catalog
        && (!matches!(target, ConnectionTarget::Agent { .. })
            || !caller.authorization.allows(Capability::UseOwnSandboxes))
    {
        return Err(if owner_link {
            RecoveryError::Forbidden.owner_action()
        } else {
            RecoveryError::Forbidden.into_response()
        });
    }
    let guidance = "Ask the owner to check the selected target and their access in CMA, then request a new link.";
    let services = state
        .targets
        .services(caller, target)
        .await
        .map_err(|error| error.response(owner_link.then_some(guidance)))?;
    // Resolve the owned Agent even when the catalog needs just one service.
    Ok(if catalog {
        BTreeSet::from([ServiceId::new("ornn-api")])
    } else {
        services
            .into_iter()
            .filter(|service| service.as_str() != CODEX_SUBSCRIPTION_CONNECTION)
            .collect()
    })
}

pub(super) async fn start(
    State(state): State<Arc<BrowserConnections>>,
    Extension(auth): Extension<Arc<AuthState>>,
    resource: AuthenticatedResourceCaller,
    authority: Option<Extension<OwnerSessionAuthority>>,
    reader: Option<Extension<KeyReader>>,
    request: Request,
) -> Result<Response, Response> {
    let caller = &resource.context.caller;
    let headers = request.headers().clone();
    if let Some(Extension(reader)) = reader {
        if !auth.service_authorization_enabled() {
            return Err(RecoveryError::Disabled.owner_action());
        }
        reader.check(caller).map_err(RecoveryError::owner_action)?;
        let Json(input) = Json::<KeyRequest>::from_request(request, &())
            .await
            .map_err(|_| RecoveryError::Invalid.owner_action())?;
        let catalog = input.purpose.is_some();
        let required = services(&state, caller, &input.target, catalog, true).await?;
        let link = OwnerLink::new(&input.target, catalog).map_err(RecoveryError::owner_action)?;
        let response = link
            .for_key(
                &auth,
                &reader,
                &headers,
                caller,
                &required,
                input.owner_url.as_deref(),
            )
            .await
            .map_err(RecoveryError::owner_action)?;
        if services(&state, caller, &input.target, catalog, true).await? != required {
            return Err(RecoveryError::Changed.owner_action());
        }
        return Ok(response);
    }
    if request.uri().query().is_some()
        && headers.get(header::CONTENT_TYPE).is_some_and(|value| {
            value
                .as_bytes()
                .starts_with(b"application/x-www-form-urlencoded")
        })
    {
        service_authorization::start_allowed(&auth, &headers, resource.context.credential_source)
            .map_err(RecoveryError::owner_action)?;
        let Query(link) = Query::<OwnerLink>::try_from_uri(request.uri())
            .map_err(|_| RecoveryError::Invalid.owner_action())?;
        let Form(confirmation) = Form::<Confirmation>::from_request(request, &())
            .await
            .map_err(|_| RecoveryError::Invalid.owner_action())?;
        return review(
            &state,
            &auth,
            resource,
            authority,
            headers,
            link,
            Some(confirmation.confirm),
        )
        .await;
    }

    let Json(input) = Json::<AuthorizationRequest>::from_request(request, &())
        .await
        .map_err(IntoResponse::into_response)?;
    service_authorization::start_allowed(&auth, &headers, resource.context.credential_source)
        .map_err(IntoResponse::into_response)?;
    if authority.is_none_or(|Extension(authority)| authority.subject() != &caller.subject) {
        return Err(RecoveryError::Forbidden.into_response());
    }
    let required = services(
        &state,
        caller,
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    confirm: String,
}

pub(super) async fn page(
    State(state): State<Arc<BrowserConnections>>,
    Extension(auth): Extension<Arc<AuthState>>,
    resource: Option<AuthenticatedResourceCaller>,
    authority: Option<Extension<OwnerSessionAuthority>>,
    headers: HeaderMap,
    query: Result<Query<OwnerLink>, axum::extract::rejection::QueryRejection>,
) -> Result<Response, Response> {
    if !auth.service_authorization_enabled() {
        return Err(RecoveryError::Disabled.owner_action());
    }
    let Some(resource) = resource else {
        return Ok(OwnerLink::sign_in());
    };
    let Query(link) = query.map_err(|_| RecoveryError::Invalid.owner_action())?;
    review(&state, &auth, resource, authority, headers, link, None).await
}

async fn review(
    state: &BrowserConnections,
    auth: &AuthState,
    resource: AuthenticatedResourceCaller,
    authority: Option<Extension<OwnerSessionAuthority>>,
    headers: HeaderMap,
    link: OwnerLink,
    confirm: Option<String>,
) -> Result<Response, Response> {
    let caller = &resource.context.caller;
    if !auth.service_authorization_enabled() {
        return Err(RecoveryError::Disabled.owner_action());
    }
    if headers.contains_key(header::AUTHORIZATION)
        || resource.context.credential_source != CredentialSource::Retained
        || authority.is_none_or(|Extension(owner)| owner.subject() != &caller.subject)
        || !caller.authorization.allows(Capability::UseOwnSandboxes)
    {
        return Err(RecoveryError::Forbidden.owner_action());
    }
    let credential = resource
        .credential
        .ok_or_else(|| RecoveryError::Forbidden.owner_action())?;
    let (target, catalog) = link.selection().map_err(RecoveryError::owner_action)?;
    let required = services(state, caller, &target, catalog, true).await?;
    link.for_browser(
        auth,
        &headers,
        caller,
        required,
        credential.value(),
        confirm.as_deref(),
    )
    .await
    .map_err(RecoveryError::owner_action)
}
