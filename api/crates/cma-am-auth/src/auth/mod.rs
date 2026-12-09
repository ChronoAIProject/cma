//! Browser and bearer authentication against the configured identity provider.

use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};

use axum::http::HeaderMap;
use layer2_core::{Authorization, Capability, StoreError, SubjectId};
use tokio::sync::RwLock;

pub mod account_standing;
pub mod actor_links;
mod agent_keys;
pub mod bearer;
mod bearer_authorization;
mod binding;
mod bots;
mod browser_login;
mod browser_origins;
mod browser_session;
mod cookie_authorization;
mod creation_outcomes;
pub mod deferred_commands;
mod desktop;
pub mod entitlements;
pub mod flow;
mod identity;
mod identity_cooldown;
mod identity_evidence;
mod identity_flight;
pub use crate::provider::identity_http;
mod identity_lifetime;
use crate::provider::identity_observations;
pub mod identity_retry;
use crate::provider::identity_throttle;
pub use identity_throttle::RetryAfter as ProviderRetryAfter;
#[allow(dead_code, reason = "the aggregate-neutral issuer is consumed by #809")]
pub mod keys;
pub mod middleware;
#[cfg(test)]
mod nyxid_contract_tests;
pub mod nyxid_proxy;
mod oauth_commands;
pub mod organizations;
mod permissions;
pub mod persistence;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;
pub use crate::profile;
pub use crate::provider::provider_http;
mod provider_metadata;
#[cfg(test)]
mod public_contract_tests;
pub mod records;
mod refresh;
pub mod registration;
pub mod relay;
mod resource_request;
mod sandbox_prerequisite;
pub mod service_authorization;
pub mod service_portal;
pub mod session_routes;
mod sign_in_subject;
mod signup_options;
mod silent_preference;
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_resources;
pub use crate::token;
mod tokens;
mod usage_reporting;
pub mod verification_diagnostics;
pub use crate::provider::verification_error;
mod worker_credentials;
pub use worker_credentials::VerifiedAuditWriter;

pub use flow::account_router;
pub use flow::router;
pub use middleware::attach_subject;
pub use records::SignInRecords;
pub use tokens::ProviderMetadata;

use persistence::{AuthStore, SecretDigest, SubjectAuthState};
use profile::Profile;

pub const AUTH_COOKIE: &str = "cma_session";
pub const AUTH_COOKIE_DOMAIN: &str = "browser-login";
const AUTH_COOKIE_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
pub const SIGN_IN_PREFERENCE_LIFETIME: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const LOGIN_ATTEMPT_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// One minute beyond the ten-minute attempt for callback I/O and response processing.
/// This margin extends browser custody only, never the attempt's authority.
pub const BROWSER_BINDING_LIFETIME: Duration =
    Duration::from_secs(LOGIN_ATTEMPT_LIFETIME.as_secs() + 60);
/// Time of explicit logout; compared with the start of a successful interactive login.
const SIGNED_OUT_COOKIE: &str = "cma_signed_out";

/// How CMA establishes the caller attached to an HTTP request.
#[derive(Clone)]
pub enum AuthMode {
    Provider {
        base_url: String,
        client_id: String,
        client_secret: String,
        public_url: String,
    },
    Trusted {
        subject: String,
    },
}

impl std::fmt::Debug for AuthMode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Provider {
                base_url,
                client_id,
                public_url,
                ..
            } => formatter
                .debug_struct("Provider")
                .field("base_url", base_url)
                .field("client_id", client_id)
                .field("client_secret", &"<redacted>")
                .field("public_url", public_url)
                .finish(),
            Self::Trusted { subject } => formatter
                .debug_struct("Trusted")
                .field("subject", subject)
                .finish(),
        }
    }
}

pub struct AuthState {
    creation_outcomes_enabled: bool,
    create_refusal_evidence_enabled: bool,
    standing: Arc<dyn layer2_core::account_deletion::AccountStanding>,
    defer_personal_sandbox_list_standing: bool,
    account_deletion_enabled: bool,
    privacy_export_enabled: bool,
    binding_diagnostics_enabled: bool,
    platform_settings: Option<Arc<layer2_core::PlatformSettingsService>>,
    bot_father_username: Option<String>,
    agent_key_service_id: Option<String>,
    oauth_api_resource: Option<String>,
    runtime_switch_reader: Option<worker_credentials::RuntimeSwitchReaderBinding>,
    resource_request_enabled: bool,
    proxy_require_request_proof: bool,
    silent_sign_in_enabled: bool,
    runtime_policy: Option<Arc<cma_runtime_policy::SnapshotCell>>,
    pub(super) legal_terms: Option<layer2_core::legal_consent::LegalTerms>,
    browser_session_join_enabled: bool,
    service_authorization: Option<Arc<dyn service_authorization::GrantAuthority>>,
    retirement_wake: Option<Arc<dyn service_authorization::RetirementWake>>,
    #[cfg(test)]
    preference_clock: fn() -> SystemTime,
    identity_proxy: Option<nyxid_proxy::jwt::Verifier>,
    proxy_replay_principal_enabled: bool,
    bindings: Option<Arc<layer2_core::sandbox::binding::BindingAccessService>>,
    mode: AuthMode,
    pub(super) internal_base_url: Option<String>,
    /// Browser-facing NyxID origin used for registration handoffs.
    pub(super) nyxid_public_url: String,
    browser_origins: Vec<String>,
    pub(super) http: reqwest::Client,
    pub(super) metadata: RwLock<Option<ProviderMetadata>>,
    identity_store: Arc<dyn identity_flight::IdentityStore>,
    identity_cooldowns: identity_cooldown::Cooldowns,
    verification_slots: tokio::sync::Semaphore,
    cookie_verifications: cookie_authorization::VerificationFlights,
    bearer_verifications: bearer_authorization::VerificationFlights,
    pub(in crate::auth) signup_options_cache: signup_options::SignupOptionsCache,
    pub(super) store: Arc<dyn AuthStore>,
    pub(super) records: Option<SignInRecords>,
    spend: Option<Arc<dyn registration::RegistrationPolicy>>,
    registration_capacity: Option<Arc<dyn registration::RegistrationCapacity>>,
}

pub struct RequestAuth {
    pub binding: Option<layer2_core::sandbox::binding::BindingPrincipal>,
    pub credential_source: layer2_core::resource_access::CredentialSource,
    pub subject: SubjectId,
    pub authorization: Authorization,
    pub profile: Profile,
    pub delegated_credential: Option<String>,
}

impl AuthState {
    /// Build auth state with separate NyxID back-channel and browser origins.
    pub fn with_store_and_nyxid_public_url(
        mode: AuthMode,
        records: Option<SignInRecords>,
        store: Arc<dyn AuthStore>,
        nyxid_public_url: Option<String>,
    ) -> Arc<Self> {
        let nyxid_public_url = match (&mode, nyxid_public_url) {
            (AuthMode::Provider { .. }, Some(url)) => url,
            (AuthMode::Provider { .. }, None) => {
                panic!("provider auth requires a configured NyxID public URL")
            }
            (AuthMode::Trusted { .. }, _) => String::new(),
        };
        let browser_origins = match &mode {
            AuthMode::Provider { public_url, .. } => {
                vec![public_url.trim_end_matches('/').to_owned()]
            }
            AuthMode::Trusted { .. } => vec![],
        };
        Arc::new(Self {
            standing: Arc::new(layer2_core::account_deletion::AvailableAccounts),
            defer_personal_sandbox_list_standing: false,
            account_deletion_enabled: false,
            privacy_export_enabled: false,
            binding_diagnostics_enabled: false,
            platform_settings: None,
            bot_father_username: None,
            bindings: None,
            agent_key_service_id: None,
            oauth_api_resource: None,
            runtime_switch_reader: None,
            resource_request_enabled: false,
            proxy_require_request_proof: false,
            silent_sign_in_enabled: false,
            runtime_policy: None,
            legal_terms: None,
            browser_session_join_enabled: false,
            service_authorization: None,
            retirement_wake: None,
            #[cfg(test)]
            preference_clock: SystemTime::now,
            identity_proxy: None,
            proxy_replay_principal_enabled: false,
            internal_base_url: matches!(mode, AuthMode::Provider { .. })
                .then(provider_metadata::internal_base_url_from_env)
                .flatten(),
            mode,
            nyxid_public_url,
            browser_origins,
            records,
            spend: None,
            registration_capacity: None,
            store,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::none())
                .http1_only()
                .pool_max_idle_per_host(64)
                .tcp_nodelay(true)
                .build()
                .expect("the rustls HTTP client builds"),
            metadata: RwLock::new(None),
            identity_store: Arc::new(identity_flight::MemoryIdentityStore::default()),
            identity_cooldowns: identity_cooldown::Cooldowns::default(),
            verification_slots: tokio::sync::Semaphore::new(64),
            cookie_verifications: cookie_authorization::VerificationFlights::default(),
            bearer_verifications: bearer_authorization::VerificationFlights::default(),
            signup_options_cache: signup_options::SignupOptionsCache::default(),
            creation_outcomes_enabled: false,
            create_refusal_evidence_enabled: false,
        })
    }

    pub fn with_silent_sign_in(mut self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("auth configured before sharing")
            .silent_sign_in_enabled = enabled;
        self
    }

    pub fn with_runtime_policy(
        mut self: Arc<Self>,
        policy: Arc<cma_runtime_policy::SnapshotCell>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("auth configured before sharing")
            .runtime_policy = Some(policy);
        self
    }

    fn allows_silent_sign_in(&self) -> bool {
        use cma_runtime_policy::{RuntimePolicyReader, RuntimeSwitchKey};
        self.runtime_policy
            .as_ref()
            .map_or(self.silent_sign_in_enabled, |policy| {
                policy
                    .for_operation(std::time::Instant::now())
                    .enabled(RuntimeSwitchKey::SilentSignIn)
                    == Some(true)
            })
    }

    pub fn requires_credential(&self) -> bool {
        matches!(self.mode, AuthMode::Provider { .. })
    }

    /// Resolve and, when possible, refresh the owner's bearer for background
    /// resource credential operations. The value never enters a resource aggregate.
    pub async fn delegated_credential_for(
        &self,
        subject: &SubjectId,
    ) -> Result<Option<persistence::SecretValue>, StoreError> {
        let Some(mut state) = self.store.subject(subject).await? else {
            return Ok(None);
        };
        if &state.subject != subject {
            return Err(StoreError::Malformed(
                "subject credential crossed its identity boundary".into(),
            ));
        }
        refresh::refresh_if_needed(self, &mut state).await?;
        Ok(state.tokens.and_then(|tokens| {
            (tokens.expires_at > SystemTime::now()).then_some(tokens.access_token)
        }))
    }

    pub(super) fn secure_cookies(&self) -> bool {
        matches!(
            &self.mode,
            AuthMode::Provider { public_url, .. }
                if reqwest::Url::parse(public_url).is_ok_and(|url| url.scheme() == "https")
        )
    }

    pub fn trusted_authorization() -> Authorization {
        Authorization::new([
            Capability::CreateSandbox,
            Capability::UseOwnSandboxes,
            Capability::DeleteOwnSandbox,
            Capability::ManageOwnProfiles,
            Capability::PublishTriggers,
            Capability::LaunchTriggers,
        ])
    }

    pub async fn resolve_request(
        &self,
        headers: &HeaderMap,
    ) -> Result<Option<RequestAuth>, StoreError> {
        self.resolve_request_with_proxy_inventory(headers, false, None, false, false)
            .await
    }

    async fn resolve_request_with_proxy_inventory(
        &self,
        headers: &HeaderMap,
        personal_inventory: bool,
        browser_proof: Option<&mut Option<relay::BrowserRelayProof>>,
        read_only: bool,
        need_profile: bool,
    ) -> Result<Option<RequestAuth>, StoreError> {
        if self.rejects_unverified_proxy_headers(headers) {
            return Ok(None);
        }
        if headers.contains_key(nyxid_proxy::HEADER) {
            if self.identity_proxy.is_some() {
                return self.proxy_request(headers, personal_inventory).await;
            }
            nyxid_proxy::note_disabled();
        }
        let bearer = match bearer::bearer_token(headers) {
            Some(token) if agent_keys::is_agent_key(&token) => {
                if self.bindings.is_some() {
                    if let Some(request) = self.binding_request(token.clone()).await? {
                        return Ok(Some(request));
                    }
                    if self.is_known_binding_key(&token).await? {
                        return Ok(None);
                    }
                }
                if self.agent_key_service_id.is_none() {
                    use verification_diagnostics::{record, Endpoint, Reason, Stage};
                    record(
                        Endpoint::AgentKey,
                        Stage::Configuration,
                        Reason::MissingConfiguration,
                        None,
                        &verification_error::ProviderVerificationError::Rejected(
                            "agent key service verification is not configured".into(),
                        ),
                    );
                    return Ok(None);
                }
                return identity::request_for_bearer(self, token).await;
            }
            other => other,
        };
        match &self.mode {
            AuthMode::Trusted { subject } => Ok(Some(RequestAuth {
                binding: None,
                credential_source: layer2_core::resource_access::CredentialSource::Retained,
                subject: SubjectId::new(subject),
                authorization: Self::trusted_authorization(),
                profile: Profile::default(),
                delegated_credential: None,
            })),
            AuthMode::Provider { .. } => {
                if let Some(cookie) = session_routes::request_cookie(headers, AUTH_COOKIE) {
                    let id = SecretDigest::identify(AUTH_COOKIE_DOMAIN, cookie);
                    if let Some((login, state)) = self.read_browser_session(&id).await? {
                        return self
                            .resolve_browser_session(id, login, state, browser_proof, read_only)
                            .await;
                    }
                }
                let Some(token) = bearer else {
                    return Ok(None);
                };
                identity::request_for_bearer_with_profile(self, token, need_profile).await
            }
        }
    }
}

fn rebase(endpoint: &str, base: &str) -> Result<String, String> {
    let endpoint = reqwest::Url::parse(endpoint)
        .map_err(|error| format!("identity endpoint is not a URL: {error}"))?;
    let mut base = reqwest::Url::parse(base)
        .map_err(|error| format!("identity base URL is not usable: {error}"))?;
    base.set_path(endpoint.path());
    base.set_query(endpoint.query());
    base.set_fragment(None);
    Ok(base.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn trusted_mode_attaches_only_daily_authority() {
        let auth = AuthState::in_memory(
            AuthMode::Trusted {
                subject: "developer".into(),
            },
            None,
        );
        let resolved = auth
            .resolve_request(&HeaderMap::new())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(resolved.subject.as_str(), "developer");
        assert!(resolved.authorization.allows(Capability::UseOwnSandboxes));
        assert!(!resolved.authorization.allows(Capability::ConfigurePlatform));
    }

    #[test]
    fn provider_diagnostics_redact_the_client_secret() {
        let mode = AuthMode::Provider {
            base_url: "https://identity.example".into(),
            client_id: "client".into(),
            client_secret: "never-print-me".into(),
            public_url: "https://cma.example".into(),
        };
        assert!(!format!("{mode:?}").contains("never-print-me"));
    }

    #[test]
    fn endpoint_rebasing_preserves_only_the_provider_path_and_query() {
        assert_eq!(
            rebase(
                "https://public.example/oauth/token?audience=cma",
                "http://identity.internal:9090"
            )
            .unwrap(),
            "http://identity.internal:9090/oauth/token?audience=cma"
        );
    }

    #[tokio::test]
    async fn provider_http_client_reuses_http1_keep_alive_connections() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let accepts = Arc::new(AtomicUsize::new(0));
        let seen = accepts.clone();
        let server = tokio::spawn(async move {
            let (mut stream, _) = tokio::time::timeout(Duration::from_secs(2), listener.accept())
                .await
                .expect("first request must connect")
                .unwrap();
            seen.fetch_add(1, Ordering::SeqCst);
            for _ in 0..2 {
                let mut raw = Vec::new();
                let mut chunk = [0u8; 256];
                while !raw.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read =
                        tokio::time::timeout(Duration::from_secs(2), stream.read(&mut chunk))
                            .await
                            .expect("pooled connection must carry both HTTP/1.1 requests")
                            .unwrap();
                    assert!(read > 0);
                    raw.extend_from_slice(&chunk[..read]);
                }
                stream
                    .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                    .await
                    .unwrap();
            }
        });
        let auth = AuthState::in_memory(
            AuthMode::Trusted {
                subject: "developer".into(),
            },
            None,
        );
        let url = format!("http://{addr}/health");
        for _ in 0..2 {
            let response = auth.http.get(&url).send().await.unwrap();
            assert_eq!(response.status(), reqwest::StatusCode::OK);
            let _ = response.bytes().await.unwrap();
        }
        server.await.unwrap();
        assert_eq!(accepts.load(Ordering::SeqCst), 1);
    }
}
