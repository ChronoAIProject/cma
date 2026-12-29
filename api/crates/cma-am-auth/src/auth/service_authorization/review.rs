//! Stateless owner review. All link fields are public selectors. A digest only
//! detects a changed selection, and never substitutes for a permission check.
use super::*;
use axum::response::Html;
use layer1_public::rest::repository_connection_facts::ConnectionTarget;
use layer2_core::Caller;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub const START_PATH: &str = "/auth/service-authorization/start";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnerLink {
    target: String,
    purpose: Option<String>,
    scope: String,
}

pub struct ServiceScope {
    // Pinned provider identity and validated public slug, by required service.
    pub(super) services: BTreeMap<ServiceId, (String, String)>,
    pub(super) missing: BTreeSet<ServiceId>,
    pub(super) unsupported: bool,
}

fn fingerprint(value: impl Serialize) -> String {
    let bytes = serde_json::to_vec(&value).expect("string service identifiers serialize");
    format!("{:x}", Sha256::digest(bytes))
}

impl ServiceScope {
    pub(super) fn confirmation(&self, owner: &SubjectId) -> String {
        fingerprint((owner, &self.services, &self.missing, self.unsupported))
    }

    fn status(&self) -> &'static str {
        if self.unsupported {
            "unknown"
        } else if self.missing.is_empty() {
            "authorized"
        } else {
            "authorization_required"
        }
    }
}

async fn inspect(
    auth: &AuthState,
    required: &BTreeSet<ServiceId>,
    token: &SecretValue,
) -> Option<ServiceScope> {
    let provider = auth.service_authorization.as_ref()?;
    provider_evidence(
        "required_grant",
        provider.scope_with_token(auth, required, token),
    )
    .await
    .filter(|scope| {
        !required.is_empty()
            && scope.services.keys().eq(required.iter())
            && scope.missing.is_subset(required)
    })
}

impl OwnerLink {
    pub fn sign_in() -> Response {
        let mut response = document(
            "Sign in to CMA",
            r#"<p>Sign in with the account that requested access, then reopen this link.</p>
            <a href="/auth/login" target="_blank" rel="noreferrer">Sign in to CMA</a>"#,
        );
        *response.status_mut() = StatusCode::UNAUTHORIZED;
        response
    }

    pub fn new(target: &ConnectionTarget, catalog: bool) -> Result<Self, RecoveryError> {
        Ok(Self {
            target: serde_json::to_string(target).map_err(|_| RecoveryError::Invalid)?,
            purpose: catalog.then(|| "skill_catalog".into()),
            scope: String::new(),
        })
    }

    pub fn selection(&self) -> Result<(ConnectionTarget, bool), RecoveryError> {
        if self.scope.len() != 64
            || self
                .purpose
                .as_deref()
                .is_some_and(|v| v != "skill_catalog")
        {
            return Err(RecoveryError::Invalid);
        }
        let target = serde_json::from_str(&self.target).map_err(|_| RecoveryError::Invalid)?;
        Ok((target, self.purpose.is_some()))
    }

    fn revision(&self, owner: &SubjectId, scope: &ServiceScope) -> String {
        fingerprint((owner, &self.target, &self.purpose, &scope.services))
    }

    fn url(
        &self,
        auth: &AuthState,
        owner: &SubjectId,
        scope: &ServiceScope,
    ) -> Result<Url, RecoveryError> {
        let AuthMode::Provider { public_url, .. } = &auth.mode else {
            return Err(RecoveryError::Disabled);
        };
        let mut url = Url::parse(public_url).map_err(|_| RecoveryError::Unknown)?;
        if url.scheme() != "https"
            || url.path() != "/"
            || url.origin().ascii_serialization() != public_url.trim_end_matches('/')
        {
            return Err(RecoveryError::Unknown);
        }
        url.set_path(START_PATH);
        url.query_pairs_mut()
            .append_pair("target", &self.target)
            .append_pair("scope", &self.revision(owner, scope));
        if let Some(purpose) = &self.purpose {
            url.query_pairs_mut().append_pair("purpose", purpose);
        }
        // Leave room for the method and HTTP version on an 8 KiB request line.
        if url.as_str().len() > 7500 {
            return Err(RecoveryError::Invalid);
        }
        Ok(url)
    }

    pub async fn for_key(
        &self,
        auth: &AuthState,
        reader: &KeyReader,
        headers: &HeaderMap,
        caller: &Caller,
        required: &BTreeSet<ServiceId>,
        previous: Option<&str>,
    ) -> Result<Response, RecoveryError> {
        if required.is_empty() {
            return Err(RecoveryError::Changed);
        }
        let scope = reader
            .read(auth, headers, caller, |token| async move {
                inspect(auth, required, &token).await
            })
            .await?
            .ok_or(RecoveryError::Unknown)?;
        let url = self.url(auth, &caller.subject, &scope)?;
        if previous.is_some_and(|prior| prior != url.as_str()) {
            return Err(RecoveryError::Changed);
        }
        Ok((
            [(header::CACHE_CONTROL, "private, no-store")],
            Json(serde_json::json!({
                "status":scope.status(), "owner_url":url.as_str(),
            })),
        )
            .into_response())
    }

    pub async fn for_browser(
        &self,
        auth: &AuthState,
        headers: &HeaderMap,
        caller: &Caller,
        required: BTreeSet<ServiceId>,
        credential: &str,
        confirm: Option<&str>,
    ) -> Result<Response, RecoveryError> {
        let owner = &caller.subject;
        let key = browser_key(headers)?;
        live_session(auth, &key, owner).await?;
        let token = SecretValue::new(credential.into());
        let scope = inspect(auth, &required, &token)
            .await
            .ok_or(RecoveryError::Unknown)?;
        live_session(auth, &key, owner).await?;
        if self.scope != self.revision(owner, &scope) {
            return Err(RecoveryError::Changed);
        }
        let reviewed = scope.confirmation(owner);
        if let Some(confirm) = confirm {
            if reviewed != confirm || scope.missing.is_empty() {
                return Err(RecoveryError::Changed);
            }
            let path = match self.selection()?.0 {
                ConnectionTarget::Agent { id } => format!("/agents/{id}"),
                ConnectionTarget::Sandbox { id } => format!("/sandboxes/{id}"),
                _ => "/agent-manager".into(),
            };
            return begin(auth, headers, owner, required, &path, Some(confirm)).await;
        }
        Ok(page(&scope, &reviewed, self.purpose.is_some()))
    }
}

fn page(scope: &ServiceScope, reviewed: &str, catalog: bool) -> Response {
    let title = if catalog {
        "Review skills catalog access"
    } else {
        "Review service access"
    };
    let mut content = String::new();
    if scope.missing.is_empty() {
        content.push_str(
            "<p>All requested services are already authorized. You can close this page.</p>",
        );
    } else {
        if scope.unsupported {
            content.push_str("<p>CMA cannot check your current authorization with this sign-in. Review all requested services.</p>");
        }
        content.push_str("<p>CMA is asking to use the following services on your account.</p><ul>");
        for service in &scope.missing {
            let slug = &scope.services[service].1;
            // The provider reader accepts only letters, digits, hyphens and underscores.
            let label = match slug.as_str() {
                "ornn-api" => "Ornn skills catalog",
                "api-github" => "GitHub",
                "chrono-llm-public" => "Chrono LLM (public)",
                other => other,
            };
            content.push_str(&format!("<li>{label}</li>"));
        }
        content.push_str(&format!(
            r#"</ul>
            <p>You’ll confirm access on NyxID. Your Sandbox keys will stay the same.</p>
            <form method="post">
                <button name="confirm" value="{reviewed}">Continue to NyxID</button>
            </form>
            <p>To decline, close this page.</p>"#
        ));
    }
    document(title, &content)
}

fn document(title: &str, content: &str) -> Response {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    // A standalone, script-free browser form like the consent callback page.
    const STYLE: &str = r#"
        :root { color-scheme: light dark; font: 100%/1.55 system-ui, sans-serif; }
        main { max-width: 31rem; margin: 10vh auto; padding: 0 1rem; overflow-wrap: anywhere; }
        h1 { font-size: 1.65rem; line-height: 1.2; letter-spacing: -.025em; }
        ul { padding: 1rem 2rem; background: color-mix(in srgb, CanvasText 5%, Canvas); border-radius: .75rem; }
        li { padding: .2rem; font-weight: 600; }
        button { font: inherit; font-weight: 600; color: Canvas; background: CanvasText; border: 0;
                 border-radius: .6rem; cursor: pointer; padding: .7rem 1.1rem; margin-top: .5rem; }
        button:focus-visible { outline: 2px solid CanvasText; outline-offset: 3px; }
    "#;
    let hash = STANDARD.encode(Sha256::digest(STYLE.as_bytes()));
    let policy = format!(
        "default-src 'none'; style-src 'sha256-{hash}'; base-uri 'none'; frame-ancestors 'none'"
    );
    let html = format!(
        r#"<!doctype html><html lang="en"><meta charset="utf-8">
        <meta name="viewport" content="width=device-width,initial-scale=1">
        <title>{title}</title><style>{STYLE}</style>
        <main><h1>{title}</h1>{content}</main></html>"#
    );
    (
        [
            (header::CACHE_CONTROL, "private, no-store"),
            (header::REFERRER_POLICY, "origin"),
            (header::CONTENT_SECURITY_POLICY, &policy),
        ],
        Html(html),
    )
        .into_response()
}
