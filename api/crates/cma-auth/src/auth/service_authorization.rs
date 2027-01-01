//! Incremental service authorization for an existing personal browser session.

use std::{
    collections::BTreeSet,
    future::Future,
    sync::Arc,
    time::{Duration, SystemTime},
};

use axum::{
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{
    resource_access::CredentialSource, sandbox::RetirementAuthorityVersion, ServiceId, StoreError,
    SubjectId,
};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::owner_grant_fence::{
    open_owner_grant, owner_grant_standing, publish_owner_grant, OwnerGrantCredential,
    OwnerGrantObservation,
};

use super::{
    flow::{code_challenge, return_target::app_return_target},
    persistence::{LoginAttempt, SecretDigest, SecretValue},
    session_routes::request_cookie,
    token::random_token,
    AuthMode, AuthState, AUTH_COOKIE, AUTH_COOKIE_DOMAIN, LOGIN_ATTEMPT_LIFETIME,
};

mod key;
pub use key::KeyReader;
mod nyxid;
mod review;
pub use review::{OwnerLink, ServiceScope, START_PATH};
mod routes;
pub use routes::router;
pub const CALLBACK_PATH: &str = "/auth/service-authorization/callback";
pub const ATTEMPT_DOMAIN: &str = "service-authorization-attempt";
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(10);

pub use crate::RecoveryIntent;

pub struct VerifiedAccountGrant {
    pub subject: SubjectId,
    pub status: GrantStatus,
    pub management_credential_unsupported: bool,
    pub management_url: Option<Url>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantStatus {
    Unknown,
    Authorized,
    Partial,
    Expired,
    NotGranted,
    #[cfg(any(test, feature = "test-support"))]
    Revoked,
}

pub struct ConsentIdentity {
    pub subject: SubjectId,
    pub issuer: String,
    pub missing: BTreeSet<ServiceId>,
}

#[async_trait::async_trait]
pub trait RetirementWake: Send + Sync {
    async fn wake_retirement(&self, owner: &SubjectId) -> Result<(), StoreError>;
    fn notify_retirement_wake(&self);
}

/// Only a reviewed provider integration may implement a grant read or issue consent.
/// None means the provider could not attest to the requested scope. It carries
/// no information about the presence or absence of a grant.
#[async_trait::async_trait]
pub trait GrantAuthority: Send + Sync {
    fn issuer(&self) -> Option<&Url>;

    fn authorization_origin(&self) -> Option<&Url> {
        self.issuer()
    }

    /// Browser management is a configured provider destination, independent
    /// of whether the current credential can read a grant.
    fn management_url(&self) -> Option<Url> {
        None
    }

    async fn account(
        &self,
        auth: &AuthState,
        subject: &SubjectId,
    ) -> Result<Option<VerifiedAccountGrant>, StoreError>;

    /// Read with this already verified credential only. Never refresh on behalf of a key.
    async fn account_with_token(
        &self,
        _auth: &AuthState,
        _subject: &SubjectId,
        _token: &SecretValue,
    ) -> Result<Option<VerifiedAccountGrant>, StoreError> {
        Ok(None)
    }

    async fn scope_with_token(
        &self,
        _auth: &AuthState,
        _required: &BTreeSet<ServiceId>,
        _token: &SecretValue,
    ) -> Result<Option<ServiceScope>, StoreError> {
        Ok(None)
    }

    async fn retirement_authority_version(
        &self,
        _auth: &AuthState,
        _token: &SecretValue,
        _required: &BTreeSet<ServiceId>,
    ) -> Result<Option<RetirementAuthorityVersion>, StoreError> {
        Ok(None)
    }

    /// Authoritative, complete missing subset for this issuer, subject and set.
    async fn missing(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
    ) -> Result<Option<BTreeSet<ServiceId>>, StoreError>;

    async fn consent_url(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
        state: &str,
        s256_challenge: &str,
        reviewed: Option<&str>,
    ) -> Result<Option<Url>, StoreError>;

    /// Verify the code, issuer, subject, redirect URI and S256 proof. Recovery
    /// never replaces identity credentials belonging to the original session.
    async fn redeem(
        &self,
        auth: &AuthState,
        intent: &RecoveryIntent,
        code: &str,
        verifier: &SecretValue,
    ) -> Result<Option<ConsentIdentity>, StoreError>;
}

struct Unsupported;

#[async_trait::async_trait]
impl GrantAuthority for Unsupported {
    fn issuer(&self) -> Option<&Url> {
        None
    }

    async fn account(
        &self,
        _: &AuthState,
        _: &SubjectId,
    ) -> Result<Option<VerifiedAccountGrant>, StoreError> {
        Ok(None)
    }

    async fn missing(
        &self,
        _: &AuthState,
        _: &RecoveryIntent,
    ) -> Result<Option<BTreeSet<ServiceId>>, StoreError> {
        Ok(None)
    }

    async fn consent_url(
        &self,
        _: &AuthState,
        _: &RecoveryIntent,
        _: &str,
        _: &str,
        _: Option<&str>,
    ) -> Result<Option<Url>, StoreError> {
        Ok(None)
    }

    async fn redeem(
        &self,
        _: &AuthState,
        _: &RecoveryIntent,
        _: &str,
        _: &SecretValue,
    ) -> Result<Option<ConsentIdentity>, StoreError> {
        Ok(None)
    }
}

impl AuthState {
    pub fn with_retirement_wake(mut self: Arc<Self>, wake: Arc<dyn RetirementWake>) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure before sharing")
            .retirement_wake = Some(wake);
        self
    }

    pub fn retirement_wake_enabled(&self) -> bool {
        self.retirement_wake.is_some()
    }

    pub(super) fn notify_retirement_wake(&self) {
        if let Some(wake) = &self.retirement_wake {
            wake.notify_retirement_wake();
        }
    }

    pub(super) async fn wake_retirement(&self, owner: &SubjectId) -> Result<(), StoreError> {
        let Some(wake) = &self.retirement_wake else {
            return Ok(());
        };
        tokio::time::timeout(Duration::from_secs(3), wake.wake_retirement(owner))
            .await
            .map_err(|_| {
                StoreError::Unavailable("retirement wake acknowledgement timed out".into())
            })?
    }

    pub fn with_service_authorization(
        mut self: Arc<Self>,
        enabled: bool,
        config: Option<&crate::service_config::ServiceAuthorizationConfig>,
    ) -> Arc<Self> {
        if enabled && matches!(self.mode, AuthMode::Provider { .. }) {
            let provider: Arc<dyn GrantAuthority> = config
                .and_then(|config| nyxid::Nyxid::new(&self, config))
                .map(|provider| Arc::new(provider) as Arc<dyn GrantAuthority>)
                .unwrap_or_else(|| Arc::new(Unsupported));
            Arc::get_mut(&mut self)
                .expect("configure before sharing")
                .service_authorization = Some(provider);
        }
        self
    }

    /// Bind the provider's consent evidence to the retained credential supplied by the worker.
    pub async fn retirement_authority_version(
        &self,
        owner: &SubjectId,
        token: &SecretValue,
        required: &BTreeSet<ServiceId>,
    ) -> Result<Option<RetirementAuthorityVersion>, StoreError> {
        let Some(provider) = self.service_authorization.as_ref() else {
            return Ok(None);
        };
        self.fenced_owner_grant(
            owner,
            token,
            provider.retirement_authority_version(self, token, required),
        )
        .await
    }

    // formal: no decision — Forward the provider consent read under the existing time limit.
    pub(super) async fn observe_sandbox_approval_consent(
        &self,
        token: &str,
    ) -> Result<Option<[u8; 16]>, StoreError> {
        tokio::time::timeout(
            Duration::from_secs(3),
            nyxid::approval_consent_id(self, token),
        )
        .await
        .map_err(|_| StoreError::Unavailable("service consent read timed out".into()))?
    }

    // formal: core — Fence the provider read with retained custody and use the exact service scope. | renewal_scope_coverage
    pub(super) async fn sandbox_renewal_grant(
        &self,
        owner: &SubjectId,
        token: &SecretValue,
        required: &BTreeSet<ServiceId>,
    ) -> Result<Option<RetirementAuthorityVersion>, StoreError> {
        self.fenced_owner_grant(owner, token, nyxid::renewal_grant(self, token, required))
            .await
    }

    // formal: core — Apply owner_grant_standing, open_owner_grant and publish_owner_grant to the ordered standing, opening custody, provider and final custody observations. | owner_grant_fence::publish_owner_grant
    async fn fenced_owner_grant(
        &self,
        owner: &SubjectId,
        token: &SecretValue,
        read: impl std::future::Future<Output = Result<Option<RetirementAuthorityVersion>, StoreError>>,
    ) -> Result<Option<RetirementAuthorityVersion>, StoreError> {
        if !owner_grant_standing(self.standing.authoritative(owner).await)
            .map_err(|_| StoreError::Unavailable("owner account standing is unavailable".into()))?
        {
            return Ok(None);
        }
        let Some(before) = self.store.subject(owner).await? else {
            return Ok(None);
        };
        let now = SystemTime::now();
        let before = OwnerGrantObservation {
            subject: before.subject.as_str(),
            incarnation: &before.incarnation,
            generation: before.token_generation,
            credential: before.tokens.as_ref().map(|tokens| OwnerGrantCredential {
                access_token: tokens.access_token.expose(),
                remaining_nanos: tokens
                    .expires_at
                    .duration_since(now)
                    .ok()
                    .map(|remaining| remaining.as_nanos()),
            }),
        };
        let Some(fence) = open_owner_grant(owner.as_str(), &before, token.expose()) else {
            return Ok(None);
        };
        let observed = read.await?;
        let after = self.store.subject(owner).await?;
        let after = after.as_ref().map(|state| {
            let now = SystemTime::now();
            OwnerGrantObservation {
                subject: state.subject.as_str(),
                incarnation: &state.incarnation,
                generation: state.token_generation,
                credential: state.tokens.as_ref().map(|tokens| OwnerGrantCredential {
                    access_token: tokens.access_token.expose(),
                    remaining_nanos: tokens
                        .expires_at
                        .duration_since(now)
                        .ok()
                        .map(|remaining| remaining.as_nanos()),
                }),
            }
        });
        Ok(
            publish_owner_grant(&fence, after.as_ref(), observed).map(|(version, generation)| {
                RetirementAuthorityVersion {
                    token_generation: Some(generation),
                    ..version
                }
            }),
        )
    }

    pub async fn retirement_token_generation(&self, owner: &SubjectId) -> Result<u64, StoreError> {
        Ok(self
            .store
            .subject(owner)
            .await?
            .map_or(0, |state| state.token_generation))
    }

    pub fn service_authorization_enabled(&self) -> bool {
        self.service_authorization.is_some()
    }

    pub fn service_authorization_recovery_available(&self) -> bool {
        self.service_authorization
            .as_ref()
            .and_then(|grant| grant.issuer())
            .is_some()
    }
}

#[derive(Debug, Clone, Copy)]
pub enum RecoveryError {
    Disabled,
    Forbidden,
    Invalid,
    Changed,
    Unknown,
}

fn browser_key(headers: &HeaderMap) -> Result<SecretDigest, RecoveryError> {
    let value = request_cookie(headers, AUTH_COOKIE).ok_or(RecoveryError::Forbidden)?;
    Ok(SecretDigest::identify(AUTH_COOKIE_DOMAIN, value))
}

async fn live_session(
    auth: &AuthState,
    key: &SecretDigest,
    subject: &SubjectId,
) -> Result<(), RecoveryError> {
    let login = auth
        .store
        .browser_login(key)
        .await
        .map_err(|_| RecoveryError::Unknown)?;
    if !login.is_some_and(|login| &login.subject == subject && login.expires_at > SystemTime::now())
        || auth
            .standing
            .erasing(subject)
            .await
            .map_err(|_| RecoveryError::Unknown)?
    {
        return Err(RecoveryError::Forbidden);
    }
    Ok(())
}

pub fn start_allowed(
    auth: &AuthState,
    headers: &HeaderMap,
    source: CredentialSource,
) -> Result<(), RecoveryError> {
    if !auth.service_authorization_enabled() {
        return Err(RecoveryError::Disabled);
    }
    if source != CredentialSource::Retained || !auth.permits_browser_origin(headers) {
        return Err(RecoveryError::Forbidden);
    }
    Ok(())
}

fn return_target(value: &str) -> Result<String, RecoveryError> {
    app_return_target(value)
        .ok()
        .filter(|path| !path.starts_with("/auth/"))
        .ok_or(RecoveryError::Invalid)
}

fn login_path(return_to: &str) -> String {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("return_to", return_to)
        .finish();
    format!("/auth/login?{query}")
}

fn provider_url(auth: &AuthState, url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && Url::parse(&auth.nyxid_public_url).is_ok_and(|origin| origin.origin() == url.origin())
}

async fn provider_evidence<T>(
    operation: &'static str,
    request: impl Future<Output = Result<Option<T>, StoreError>>,
) -> Option<T> {
    match tokio::time::timeout(PROVIDER_TIMEOUT, request).await {
        Ok(Ok(evidence)) => evidence,
        Ok(Err(_)) => {
            tracing::warn!(
                operation,
                "Service authorization authority could not supply evidence"
            );
            None
        }
        Err(_) => {
            tracing::warn!(operation, "Service authorization authority timed out");
            None
        }
    }
}

pub async fn begin(
    auth: &AuthState,
    headers: &HeaderMap,
    subject: &SubjectId,
    required: BTreeSet<ServiceId>,
    return_to: &str,
    reviewed: Option<&str>,
) -> Result<Response, RecoveryError> {
    let provider = auth
        .service_authorization
        .as_ref()
        .ok_or(RecoveryError::Disabled)?;
    let issuer = provider.issuer().ok_or(RecoveryError::Unknown)?;
    let return_to = return_target(return_to)?;
    let key = browser_key(headers)?;
    live_session(auth, &key, subject).await?;

    // The allowed Origin owns the host-only cookie, including on a configured alias.
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .ok_or(RecoveryError::Forbidden)?;
    let mut intent = RecoveryIntent {
        subject: subject.clone(),
        issuer: issuer.as_str().into(),
        required,
        requested: BTreeSet::new(),
        redirect_uri: format!("{origin}{CALLBACK_PATH}"),
        return_to,
    };
    if intent.required.is_empty() {
        return Err(RecoveryError::Changed);
    }
    let missing = provider_evidence("required_grant", provider.missing(auth, &intent))
        .await
        .filter(|missing| missing.is_subset(&intent.required))
        .ok_or(RecoveryError::Unknown)?;
    if missing.is_empty() {
        return Err(RecoveryError::Changed);
    }
    intent.requested = missing;
    let state = random_token();
    let verifier = random_token();
    let challenge = code_challenge(&verifier);
    let url = provider_evidence(
        "incremental_consent",
        provider.consent_url(auth, &intent, &state, &challenge, reviewed),
    )
    .await
    .filter(|url| {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && provider
                .authorization_origin()
                .is_some_and(|origin| origin.origin() == url.origin())
    })
    .ok_or(RecoveryError::Unknown)?;
    live_session(auth, &key, subject).await?;
    let now = SystemTime::now();
    auth.store
        .put_login_attempt(LoginAttempt {
            id: SecretDigest::identify(ATTEMPT_DOMAIN, &state),
            browser_binding: key,
            verifier: SecretValue::new(verifier),
            return_to: None,
            actor_link_intent: None,
            service_authorization: Some(intent),
            silent: false,
            consent_requested: false,
            custody_reserved: false,
            started_at: Some(now),
            expires_at: now + LOGIN_ATTEMPT_LIFETIME,
        })
        .await
        .map_err(|_| RecoveryError::Unknown)?;
    tracing::debug!("Service authorization attempt opened");
    if reviewed.is_some() {
        return Ok((
            [
                (header::CACHE_CONTROL, "private, no-store"),
                (header::REFERRER_POLICY, "no-referrer"),
            ],
            axum::response::Redirect::to(url.as_str()),
        )
            .into_response());
    }
    Ok((
        [(header::CACHE_CONTROL, "private, no-store")],
        Json(serde_json::json!({
            "owner": subject.as_str(),
            "hosted_url": url.as_str(),
        })),
    )
        .into_response())
}
