//! Stateless owner review. All link fields are public selectors. A digest only
//! detects a changed selection, and never substitutes for a permission check.
use super::*;
use crate::account_access_rules::{
    owner_link_has_required_services, owner_link_length_allowed, owner_link_previous_matches,
    owner_link_public_origin, owner_link_selectors, owner_link_service_scope, owner_link_status,
    owner_review, OwnerReview,
};
use axum::response::Html;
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

    // formal: core — Report the link state from readable evidence and the missing services. | account_access_rules::owner_link_status
    fn status(&self) -> &'static str {
        owner_link_status(self.unsupported, !self.missing.is_empty())
    }
}

// formal: core — Await GrantAuthority and project the BTreeMap and BTreeSet keys in their original order. | account_access_rules::owner_link_service_scope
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
        let required: Vec<_> = required.iter().map(ServiceId::as_str).collect();
        let reported: Vec<_> = scope.services.keys().map(ServiceId::as_str).collect();
        let missing: Vec<_> = scope.missing.iter().map(ServiceId::as_str).collect();
        owner_link_service_scope(&required, &reported, &missing)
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

    /// `target` is the caller's own encoding. This crate only compares it.
    pub fn new(target: String, catalog: bool) -> Self {
        Self {
            target,
            purpose: catalog.then(|| "skill_catalog".into()),
            scope: String::new(),
        }
    }

    // formal: core — Accept only a complete digest and a known purpose. | account_access_rules::owner_link_selectors
    pub fn selection(&self) -> Result<(&str, bool), RecoveryError> {
        if !owner_link_selectors(self.scope.len(), self.purpose.as_deref()) {
            return Err(RecoveryError::Invalid);
        }
        Ok((&self.target, self.purpose.is_some()))
    }

    fn revision(&self, owner: &SubjectId, scope: &ServiceScope) -> String {
        fingerprint((owner, &self.target, &self.purpose, &scope.services))
    }

    // formal: core — Parse and render with url::Url, checking the configured origin and final byte length. | account_access_rules::owner_link_public_origin | account_access_rules::owner_link_length_allowed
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
        if !owner_link_public_origin(
            url.scheme(),
            url.path(),
            &url.origin().ascii_serialization(),
            public_url.trim_end_matches('/'),
        ) {
            return Err(RecoveryError::Unknown);
        }
        url.set_path(START_PATH);
        url.query_pairs_mut()
            .append_pair("target", &self.target)
            .append_pair("scope", &self.revision(owner, scope));
        if let Some(purpose) = &self.purpose {
            url.query_pairs_mut().append_pair("purpose", purpose);
        }
        if !owner_link_length_allowed(url.as_str().len()) {
            return Err(RecoveryError::Invalid);
        }
        Ok(url)
    }

    // formal: core — Read services only for a nonempty request, then bind any previous link to the new URL. | account_access_rules::owner_link_has_required_services | account_access_rules::owner_link_previous_matches
    pub async fn for_key(
        &self,
        auth: &AuthState,
        reader: &KeyReader,
        headers: &HeaderMap,
        caller: &Caller,
        required: &BTreeSet<ServiceId>,
        previous: Option<&str>,
    ) -> Result<Response, RecoveryError> {
        if !owner_link_has_required_services(required.len()) {
            return Err(RecoveryError::Changed);
        }
        let scope = reader
            .read(auth, headers, caller, |token| async move {
                inspect(auth, required, &token).await
            })
            .await?
            .ok_or(RecoveryError::Unknown)?;
        let url = self.url(auth, &caller.subject, &scope)?;
        if !owner_link_previous_matches(url.as_str(), previous) {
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

    #[expect(
        clippy::too_many_arguments,
        reason = "the review binds one browser, account, selection and answer"
    )]
    pub async fn for_browser(
        &self,
        auth: &AuthState,
        headers: &HeaderMap,
        caller: &Caller,
        required: BTreeSet<ServiceId>,
        credential: &str,
        return_to: &str,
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
        let reviewed = scope.confirmation(owner);
        match owner_review(
            self.scope == self.revision(owner, &scope),
            confirm.map(|confirm| confirm == reviewed),
            !scope.missing.is_empty(),
        ) {
            OwnerReview::Changed => Err(RecoveryError::Changed),
            OwnerReview::Show => Ok(page(&scope, &reviewed, self.purpose.is_some())),
            OwnerReview::Begin => {
                begin(auth, headers, owner, required, return_to, Some(&reviewed)).await
            }
        }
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
