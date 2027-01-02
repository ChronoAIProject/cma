#[cfg(test)]
use std::time::SystemTime;
use std::{sync::Arc, time::Duration};

use tokio::sync::RwLock;

use super::{
    bearer_authorization, cookie_authorization, identity_cooldown, identity_flight,
    persistence::AuthStore, provider_metadata, signup_options, AuthMode, AuthState, SignInRecords,
};

impl AuthState {
    /// Build auth state with separate NyxID back-channel and browser origins.
    // formal: open — Initialize authentication from its mode, browser origin and dependency objects. | initialize_auth_state
    pub fn with_store_and_nyxid_public_url(
        http_projection: &'static dyn super::http_projection::HttpProjection,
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
            http_projection,
            standing: Arc::new(layer2_core::account_deletion::AvailableAccounts),
            standing_reads: Default::default(),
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
            sandbox_renewal_wake: None,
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
            access_refusals: Default::default(),
            inventory_admission: Default::default(),
            verification_slots: tokio::sync::Semaphore::new(
                super::identity_retry::MAX_VERIFICATIONS,
            ),
            verification_waiters: tokio::sync::Semaphore::new(
                super::identity_retry::MAX_VERIFICATIONS,
            ),
            cookie_verifications: cookie_authorization::VerificationFlights::default(),
            bearer_verifications: bearer_authorization::VerificationFlights::default(),
            signup_options_cache: signup_options::SignupOptionsCache::default(),
            creation_outcomes_enabled: false,
            create_refusal_evidence_enabled: false,
        })
    }
}
