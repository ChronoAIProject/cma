//! Browser identity inspection and logout under the retained `/auth/session` boundary.

use std::sync::Arc;

use axum::{
    extract::{MatchedPath, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use layer2_core::{account_deletion::OwnerSessionAuthority, Authorization, Capability};

use super::{
    http_projection::{ResourceCaller, SessionCaller},
    profile::Profile,
    AuthState, AUTH_COOKIE,
};

// formal: open — Project session entitlements from current caller evidence and account standing. | session_read_entitlements
pub(super) async fn read(
    State(auth): State<Arc<AuthState>>,
    caller: Option<SessionCaller>,
    profile: Option<Extension<Profile>>,
    resource: Option<ResourceCaller>,
    authority: Option<Extension<OwnerSessionAuthority>>,
    reader: Option<Extension<layer2_core::account_deletion::AccountReadAuthority>>,
    headers: HeaderMap,
) -> Response {
    // Middleware already verified this request. A second resolution repeats
    // provider IO without adding a new authorization boundary.
    match caller {
        Some(SessionCaller(caller)) => {
            let erasing = match auth.standing.erasing(&caller.subject).await {
                Ok(erasing) => erasing,
                Err(_) => return super::account_standing::unavailable(),
            };
            let usage_reporting = match auth.usage_reporting().await {
                Ok(settings) => settings,
                Err(_) => {
                    return (
                        StatusCode::SERVICE_UNAVAILABLE,
                        [(header::CONTENT_TYPE, "application/problem+json")],
                        Json(serde_json::json!({
                            "type": "urn:chrono:problem:settings-unavailable",
                            "title": "Service Unavailable", "status": 503,
                            "detail": "Usage presentation settings could not be read.",
                            "code": "settings_unavailable",
                        })),
                    )
                        .into_response()
                }
            };
            let api_commands = !erasing
                && resource.as_ref().is_some_and(|r| {
                    r.credential.as_ref().is_some_and(|credential| {
                        use layer2_core::resource_access::CredentialSource;
                        // 中间件已核验这个凭据；只有普通 Key 可以没有过期时间。
                        let lifetime = match r.context.credential_source {
                            CredentialSource::Independent {
                                expires_at: Some(expiry),
                            } => expiry > std::time::SystemTime::now(),
                            CredentialSource::Independent { expires_at: None } => {
                                super::agent_keys::is_agent_key(credential.expose())
                            }
                            _ => false,
                        };
                        lifetime && auth.permits_oauth_or_key_commands(credential.expose())
                    }) && caller.authorization.allows(Capability::UseOwnSandboxes)
                });
            let mut body = serde_json::json!({
                "authenticated": true,
                "api_commands": api_commands,
                "usage_reporting": usage_reporting,
                "subject": caller.subject.as_str(),
                "capabilities": auth.session_entitlements(&caller, authority.as_ref().map(|Extension(authority)| authority)),
                "visitor": is_visitor(&caller.authorization),
            });
            let can_read_account = !erasing
                && caller.authorization.allows(Capability::UseOwnSandboxes)
                && (authority
                    .as_ref()
                    .is_some_and(|Extension(value)| value.subject() == &caller.subject)
                    || reader
                        .as_ref()
                        .is_some_and(|Extension(value)| value.subject() == &caller.subject));
            if can_read_account {
                if let Some(url) = auth.model_credits_management_url() {
                    body["model_credits_management_url"] = url.as_str().into();
                }
            }
            if !erasing && authority.is_some() && auth.service_authorization_enabled() {
                body["service_authorization"] = true.into();
            }
            if !erasing
                && auth.binding_diagnostics_enabled
                && caller.authorization.allows(Capability::ReadAllSandboxes)
            {
                body["binding_diagnostics"] = true.into();
            }
            if crate::account_access_rules::privacy_export_visible(
                &caller.subject,
                authority.as_ref().map(|Extension(value)| value.subject()),
                reader.as_ref().map(|Extension(value)| value.subject()),
                erasing,
                auth.privacy_export_enabled,
                caller.authorization.allows(Capability::UseOwnSandboxes),
            ) {
                body["privacy_export"] = true.into();
            }
            if let Some(terms) = auth.legal_terms_body().filter(|_| !erasing) {
                body["legal_terms"] = terms;
            }
            if !erasing {
                let profile = profile
                    .map(|Extension(profile)| profile)
                    .unwrap_or_default();
                if let (Some(map), Ok(serde_json::Value::Object(profile))) =
                    (body.as_object_mut(), serde_json::to_value(profile))
                {
                    map.extend(profile);
                }
            }
            Json(body).into_response()
        }
        None => {
            // Advertised so a client only attempts `/auth/login?prompt=none`
            // against a control plane that implements it.
            let mut body = serde_json::json!({ "authenticated": false, "silent_sign_in": auth.allows_silent_sign_in() && !super::silent_preference::suppressed(&auth,&headers).await });
            if let Some(terms) = auth.legal_terms_body() {
                body["legal_terms"] = terms;
            }
            (StatusCode::UNAUTHORIZED, Json(body)).into_response()
        }
    }
}

impl AuthState {
    pub fn with_binding_diagnostics(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("auth configured before sharing")
            .binding_diagnostics_enabled = enabled;
        self
    }

    /// Publish the terms an owner must accept, readable before sign-in.
    pub fn with_legal_terms(
        mut self: Arc<Self>,
        terms: Option<layer2_core::legal_consent::LegalTerms>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("auth configured before sharing")
            .legal_terms = terms;
        self
    }

    fn legal_terms_body(&self) -> Option<serde_json::Value> {
        self.legal_terms.as_ref().map(|terms| {
            serde_json::json!({
                "version": terms.version(),
                "terms_url": terms.terms_url(),
                "privacy_url": terms.privacy_url(),
            })
        })
    }
}

fn is_visitor(authorization: &Authorization) -> bool {
    authorization.allows(Capability::LaunchTriggers)
        && !authorization.allows(Capability::CreateSandbox)
}

pub(super) async fn logout_confirmation() -> Response {
    let nonce = super::token::random_token();
    let policy = format!(
        "default-src 'none'; script-src 'nonce-{nonce}'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'"
    );
    let page = format!(
        r#"<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Sign out of CMA</title>
<main>
<h1>Sign out of CMA</h1>
<button type="button" id="sign-out">Sign out</button>
<a href="/">Cancel</a>
<p id="status" role="status"></p>
<noscript>Enable JavaScript to sign out.</noscript>
</main>
<script nonce="{nonce}">{}</script>
</html>"#,
        include_str!("logout_confirmation.js")
    );
    (
        [
            (header::CONTENT_SECURITY_POLICY, policy),
            (header::X_FRAME_OPTIONS, "DENY".into()),
            (header::REFERRER_POLICY, "same-origin".into()),
        ],
        axum::response::Html(page),
    )
        .into_response()
}

/// The owner of one current browser login, used only to charge an explicit logout.
#[derive(Clone)]
pub struct LogoutBudgetOwner(layer2_core::SubjectId);

impl LogoutBudgetOwner {
    pub fn subject(&self) -> &layer2_core::SubjectId {
        &self.0
    }
}

pub(super) async fn logout_budget_owner(
    auth: &AuthState,
    method: &Method,
    matched: Option<&MatchedPath>,
    headers: &HeaderMap,
) -> Option<LogoutBudgetOwner> {
    if method != Method::POST
        || matched.map(MatchedPath::as_str) != Some("/auth/logout")
        || !logout_intent(auth, headers)
    {
        return None;
    }
    let mut sessions = request_cookies(headers).filter(|(name, _)| *name == AUTH_COOKIE);
    let (_, value) = sessions.next()?;
    if sessions.next().is_some() || !crate::token::is_issued_token_format(value) {
        return None;
    }
    let id = super::persistence::SecretDigest::identify(super::AUTH_COOKIE_DOMAIN, value);
    let login = auth.store.browser_login(&id).await.ok()??;
    (login.id == id && login.expires_at > std::time::SystemTime::now())
        .then_some(LogoutBudgetOwner(login.subject))
}

pub(super) async fn logout(
    State(auth): State<Arc<AuthState>>,
    verified: Option<Extension<LogoutBudgetOwner>>,
    headers: HeaderMap,
) -> Response {
    if !logout_intent(&auth, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if crate::request_audit::active() {
        let actor = match verified {
            Some(Extension(owner)) => Some(owner.0),
            None => match request_cookie(&headers, AUTH_COOKIE) {
                Some(cookie) => {
                    let id = super::persistence::SecretDigest::identify(
                        super::AUTH_COOKIE_DOMAIN,
                        cookie,
                    );
                    auth.read_browser_session(&id)
                        .await
                        .ok()
                        .flatten()
                        .map(|(login, _)| login.subject)
                }
                None => None,
            },
        };
        if let Some(subject) = actor {
            if crate::request_audit::bind(crate::request_audit::VerifiedActor {
                subject,
                channel: layer2_core::ActivityChannel::Web,
                credential: crate::request_audit::Credential::WebSession,
                scope: "personal",
            })
            .await
            .is_err()
            {
                return super::middleware::store_failure();
            }
        }
    }
    // Evidence is shared by token. Revoke only the browser login and its
    // binding, which also fences callback issuance on every replica.
    let mut failed = std::collections::HashSet::new();
    for (name, value) in request_cookies(&headers) {
        if name == AUTH_COOKIE || name.starts_with(super::flow::BINDING_COOKIE_PREFIX) {
            let revoked = auth
                .store
                .logout_browser_custody(
                    &super::persistence::SecretDigest::identify(super::AUTH_COOKIE_DOMAIN, value),
                    name != AUTH_COOKIE,
                    true,
                )
                .await;
            if let Err(error) = revoked {
                tracing::error!(error = %error, "could not revoke browser authentication");
                failed.insert(name);
            }
        }
    }
    if let Some((binding, _)) = super::silent_preference::reference(&headers) {
        if let Err(error) = auth.store.revoke_browser_binding(&binding).await {
            tracing::error!(error=%error,"could not revoke sign-in preference");
            failed.insert("cma_signed_in");
        }
    }
    let mut response = if !failed.is_empty() {
        super::middleware::store_failure()
    } else {
        StatusCode::SEE_OTHER.into_response()
    };
    if !failed.contains(AUTH_COOKIE) {
        response.headers_mut().insert(
            header::SET_COOKIE,
            expired_cookie(AUTH_COOKIE, auth.secure_cookies()),
        );
    }
    super::silent_preference::record_sign_out(&mut response, &auth);
    for (name, _) in request_cookies(&headers) {
        if name.starts_with(super::flow::BINDING_COOKIE_PREFIX) && !failed.contains(name) {
            response.headers_mut().append(
                header::SET_COOKIE,
                expired_cookie(name, auth.secure_cookies()),
            );
        }
    }
    if failed.is_empty() {
        response
            .headers_mut()
            .insert(header::LOCATION, HeaderValue::from_static("/"));
    }
    response
}

fn logout_intent(auth: &AuthState, headers: &HeaderMap) -> bool {
    let mut intent = headers.get_all("x-cma-logout").iter();
    let mut site = headers.get_all("sec-fetch-site").iter();
    auth.permits_browser_origin(headers)
        && intent.next().is_some_and(|value| value == "1")
        && intent.next().is_none()
        && site.next().is_none_or(|value| value == "same-origin")
        && site.next().is_none()
}

pub fn request_cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    request_cookies(headers).find_map(|(candidate, value)| (candidate == name).then_some(value))
}

fn request_cookies(headers: &HeaderMap) -> impl Iterator<Item = (&str, &str)> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .filter(|(_, value)| !value.is_empty())
}

pub(super) fn issued_cookie(name: &str, value: &str, secure: bool, max_age: u64) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    format!("{name}={value}; Path=/; HttpOnly{secure}; SameSite=Lax; Max-Age={max_age}")
        .parse()
        .expect("validated cookie components form a header")
}

fn expired_cookie(name: &str, secure: bool) -> HeaderValue {
    issued_cookie(name, "", secure, 0)
}

pub(super) fn urlencode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (byte as char).to_string()
            }
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn binding_diagnostics_advertisement_requires_opt_in_and_cross_owner_read() {
        for enabled in [false, true] {
            for capability in [
                Capability::ReadAllSandboxes,
                Capability::UseOwnSandboxes,
                Capability::ControlAnySandbox,
            ] {
                let auth = AuthState::in_memory(
                    crate::http_projection_fixture::PROJECTION,
                    super::super::AuthMode::Trusted {
                        subject: "operator".into(),
                    },
                    None,
                )
                .with_binding_diagnostics(enabled);
                let caller = layer2_core::Caller::new(
                    layer2_core::SubjectId::new("operator"),
                    Authorization::new([capability]),
                );
                let response = read(
                    State(auth),
                    Some(SessionCaller(caller)),
                    None,
                    None,
                    None,
                    None,
                    HeaderMap::new(),
                )
                .await;
                assert_eq!(response.status(), StatusCode::OK);
                let body = axum::body::to_bytes(response.into_body(), 16384)
                    .await
                    .unwrap();
                let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(
                    value.get("binding_diagnostics"),
                    (enabled && capability == Capability::ReadAllSandboxes)
                        .then_some(&serde_json::Value::Bool(true))
                );
            }
        }
    }

    #[test]
    fn cookies_are_host_only_http_only_and_conditionally_secure() {
        let local = issued_cookie("name", "value", false, 60);
        assert_eq!(
            local,
            "name=value; Path=/; HttpOnly; SameSite=Lax; Max-Age=60"
        );
        assert!(issued_cookie("name", "value", true, 60)
            .to_str()
            .unwrap()
            .contains("; Secure"));
    }

    #[test]
    fn url_encoding_uses_rfc_3986_unreserved_bytes() {
        assert_eq!(urlencode("http://a/b?c=d"), "http%3A%2F%2Fa%2Fb%3Fc%3Dd");
        assert_eq!(urlencode("plain-Value_1.0~"), "plain-Value_1.0~");
    }

    #[test]
    fn visitor_requires_launch_without_direct_sandbox_creation() {
        assert!(is_visitor(&Authorization::new([
            Capability::LaunchTriggers,
            Capability::UseOwnSandboxes,
        ])));
        assert!(!is_visitor(&Authorization::new([
            Capability::LaunchTriggers,
            Capability::CreateSandbox,
        ])));
        assert!(!is_visitor(&Authorization::new([
            Capability::UseOwnSandboxes,
        ])));
    }
}
