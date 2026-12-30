use axum::{
    extract::{Query, State},
    response::Html,
    routing::get,
    Extension, Router,
};
use layer2_core::account_deletion::OwnerSessionAuthority;

use super::*;
use crate::account_access_rules::{
    matches_lookup_subject, service_account_management_path, service_account_read,
    ServiceAccountRead,
};
use crate::auth::http_projection::ResourceCaller;

pub fn router(auth: Arc<AuthState>) -> Router {
    Router::new()
        .route("/auth/service-authorization", get(account))
        .route(
            CALLBACK_PATH,
            get(callback).layer(axum::middleware::map_response(
                |mut response: Response| async move {
                    response
                        .headers_mut()
                        .insert(header::REFERRER_POLICY, "no-referrer".parse().unwrap());
                    response
                },
            )),
        )
        .with_state(auth)
        .layer(axum::middleware::map_response(
            |mut response: Response| async move {
                if !response.headers().contains_key(header::CACHE_CONTROL) {
                    response.headers_mut().insert(
                        header::CACHE_CONTROL,
                        header::HeaderValue::from_static("no-store"),
                    );
                }
                response
            },
        ))
}

// formal: core — Read provider evidence through the selected key or retained owner and project the checked grant. | account_access_rules::service_account_read | account_access_rules::matches_lookup_subject | account_access_rules::service_account_management_path | account_access_rules::service_account_provider_origin
async fn account(
    State(auth): State<Arc<AuthState>>,
    ResourceCaller { context, .. }: ResourceCaller,
    authority: Option<Extension<OwnerSessionAuthority>>,
    reader: Option<Extension<KeyReader>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Response> {
    let for_key = reader.is_some();
    let auth = auth.as_ref();
    let headers = &headers;
    let subject = &context.caller.subject;
    let refusal = |error: RecoveryError| {
        if for_key {
            error.owner_action()
        } else {
            error.into_response()
        }
    };
    let provider = auth
        .service_authorization
        .as_ref()
        .ok_or_else(|| refusal(RecoveryError::Disabled))?;
    let selected = service_account_read(
        for_key,
        context.credential_source == CredentialSource::Retained,
        subject.as_str(),
        authority
            .as_ref()
            .map(|Extension(authority)| authority.subject().as_str()),
    );
    let grant = match (selected, reader) {
        (ServiceAccountRead::DirectKey, Some(Extension(reader))) => reader
            .account(auth, headers, &context.caller, provider.as_ref())
            .await
            .map_err(refusal)?,
        (ServiceAccountRead::RetainedOwner, None) => {
            let key = browser_key(headers).map_err(refusal)?;
            live_session(auth, &key, subject).await.map_err(refusal)?;
            let grant = provider_evidence("account_grant", provider.account(auth, subject)).await;
            live_session(auth, &key, subject).await.map_err(refusal)?;
            grant
        }
        _ => return Err(RecoveryError::Forbidden.into_response()),
    }
    .filter(|grant| matches_lookup_subject(subject, &grant.subject));
    let mut body = serde_json::json!({
        "owner": subject.as_str(),
        "status": grant.as_ref().map(|grant| serde_json::json!(grant.status))
            .unwrap_or_else(|| serde_json::json!("unknown")),
    });
    if grant
        .as_ref()
        .is_some_and(|grant| grant.management_credential_unsupported)
    {
        body["management_access"] = "unsupported_credential".into();
    }
    if let Some(url) = grant
        .and_then(|grant| grant.management_url)
        .or_else(|| provider.management_url())
        .filter(|url| provider_url(auth, url))
        .filter(|url| {
            service_account_management_path(for_key, url.path(), url.query(), url.fragment())
        })
    {
        body["management_url"] = url.as_str().into();
    }
    Ok(Json(body))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Callback {
    state: String,
    code: Option<String>,
    error: Option<String>,
    iss: Option<String>,
    #[serde(rename = "error_description")]
    _description: Option<String>,
    #[serde(rename = "error_uri")]
    _error_uri: Option<String>,
}

async fn callback(
    State(auth): State<Arc<AuthState>>,
    headers: HeaderMap,
    Query(callback): Query<Callback>,
) -> Result<Response, RecoveryError> {
    let provider = auth
        .service_authorization
        .as_ref()
        .ok_or(RecoveryError::Disabled)?;
    let issuer = provider.issuer().ok_or(RecoveryError::Unknown)?;
    if callback.state.len() != 64
        || !callback.state.bytes().all(|byte| byte.is_ascii_hexdigit())
        || callback.code.is_some() == callback.error.is_some()
        || callback
            .code
            .as_ref()
            .is_some_and(|code| code.is_empty() || code.len() > 2048)
        || callback
            .iss
            .as_deref()
            .is_some_and(|iss| Url::parse(iss).ok().as_ref() != Some(issuer))
    {
        return Err(RecoveryError::Invalid);
    }
    let key = browser_key(&headers)?;
    let id = SecretDigest::identify(ATTEMPT_DOMAIN, &callback.state);
    let attempt = if auth.retirement_wake_enabled() && callback.code.is_some() {
        auth.store
            .take_service_authorization_with_retirement_wake(&id, &key)
            .await
    } else {
        auth.store.take_login_attempt(&id, &key).await
    }
    .map_err(|_| RecoveryError::Unknown)?
    .ok_or(RecoveryError::Changed)?;
    let intent = attempt
        .service_authorization
        .ok_or(RecoveryError::Changed)?;
    let return_to = return_target(&intent.return_to)?;
    if attempt.expires_at <= SystemTime::now()
        || intent.issuer != issuer.as_str()
        || intent.requested.is_empty()
        || !intent.requested.is_subset(&intent.required)
    {
        return Err(RecoveryError::Changed);
    }
    live_session(&auth, &key, &intent.subject).await?;
    let outcome = match callback.code {
        Some(code) => complete(&auth, provider.as_ref(), &attempt.verifier, &intent, &code).await?,
        None if callback.error.as_deref() == Some("access_denied") => Outcome::Cancelled,
        None => Outcome::Unknown,
    };
    live_session(&auth, &key, &intent.subject).await?;
    if matches!(outcome, Outcome::ConsentConfirmed) {
        if let Err(error) = auth.wake_retirement(&intent.subject).await {
            // The consumed attempt already committed a recovery wake. A
            // lost acknowledgement here can only delay retirement dispatch.
            tracing::warn!(%error, "Could not expedite the consented owner's retirement wake");
        }
    }
    Ok(outcome.page(&return_to))
}

async fn complete(
    auth: &AuthState,
    provider: &dyn GrantAuthority,
    verifier: &SecretValue,
    intent: &RecoveryIntent,
    code: &str,
) -> Result<Outcome, RecoveryError> {
    let Some(identity) = provider_evidence(
        "redeem_consent",
        provider.redeem(auth, intent, code, verifier),
    )
    .await
    else {
        return Ok(Outcome::Unknown);
    };
    if identity.subject != intent.subject || identity.issuer != intent.issuer {
        return Err(RecoveryError::Forbidden);
    }
    match identity.missing {
        missing if missing.is_empty() => Ok(Outcome::ConsentConfirmed),
        missing if missing.is_subset(&intent.required) => Ok(Outcome::Incomplete),
        _ => Ok(Outcome::Unknown),
    }
}

enum Outcome {
    ConsentConfirmed,
    Incomplete,
    Cancelled,
    Unknown,
}

impl Outcome {
    fn page(self, return_to: &str) -> Response {
        let sign_in = matches!(self, Self::ConsentConfirmed);
        let (code, message) = match self {
            Self::ConsentConfirmed => (
                "consent_confirmed",
                "Application consent confirmed. Check service access from your draft.",
            ),
            Self::Incomplete => ("incomplete", "Required services still need authorization"),
            Self::Cancelled => ("cancelled", "Service authorization cancelled"),
            Self::Unknown => ("unknown", "Service authorization could not be verified"),
        };
        tracing::debug!(code, "Service authorization callback completed");
        let target = return_to
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        let login = if sign_in {
            let path = login_path(return_to);
            format!("<p>Your draft has not been submitted. Connections and Sandbox access must still be checked. Signing in again refreshes account access; it does not update an existing Sandbox key or resolve a pending key request.</p><a href=\"{path}\">Sign in again</a> ")
        } else {
            String::new()
        };
        (
            [
                (header::CACHE_CONTROL, "private, no-store"),
                (header::CONTENT_SECURITY_POLICY, "default-src 'none'; base-uri 'none'; frame-ancestors 'none'"),
            ],
            Html(format!(
                "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>{message}</title><main><h1>{message}</h1>{login}<a href=\"{target}\">Return to draft</a></main></html>"
            )),
        ).into_response()
    }
}

impl IntoResponse for RecoveryError {
    fn into_response(self) -> Response {
        self.response(None)
    }
}

impl RecoveryError {
    fn response(self, detail: Option<&str>) -> Response {
        let (status, code) = match self {
            Self::Disabled => (StatusCode::NOT_FOUND, "disabled"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "account_changed"),
            Self::Invalid => (StatusCode::BAD_REQUEST, "invalid_request"),
            Self::Changed => (StatusCode::CONFLICT, "authorization_changed"),
            Self::Unknown => (StatusCode::SERVICE_UNAVAILABLE, "authorization_unknown"),
        };
        tracing::debug!(code, "Service authorization request did not complete");
        let mut body = serde_json::json!({"code": code});
        if let Some(detail) = detail {
            body["detail"] = detail.into();
        }
        (
            status,
            [(header::CACHE_CONTROL, "private, no-store")],
            Json(body),
        )
            .into_response()
    }

    pub fn owner_action(self) -> Response {
        self.response(Some(match self {
            Self::Disabled => "Service authorization is disabled. Ask the owner to contact the administrator.",
            Self::Forbidden => "Ask the owner to sign in to CMA with the same account and check Sandbox use permission.",
            Self::Invalid => "Ask the owner to review a valid service request in CMA.",
            Self::Changed => "The requested services changed. Ask the owner to review a fresh link.",
            Self::Unknown => "Ask the owner to check service authorization in CMA and try again.",
        }))
    }
}
