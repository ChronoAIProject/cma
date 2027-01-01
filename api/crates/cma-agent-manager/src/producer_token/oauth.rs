//! NyxID OAuth client credentials, confined to one process and one HTTPS origin.
use super::{ProducerScope, ProducerTokenError, TokenAsk};
use super::{ProducerToken, ProducerTokenProvider};
use crate::producer_oauth_decision::{
    oauth_attempt_sequence, oauth_body_fits, oauth_cache_success, oauth_cached_error,
    oauth_exchange_expiry, oauth_form, oauth_interrupted_refresh,
    oauth_refresh_window_ms, oauth_retry_base_ms, oauth_retry_jitter_ms, oauth_sampled_cache,
    oauth_sampled_failure, oauth_status_refusal, oauth_token_valid, producer_failure,
    CachedTokenAction,
};
use async_trait::async_trait;
use serde::Deserialize;
use std::{
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::Mutex, time::Instant};
use zeroize::Zeroizing;

pub struct ClientCredentialsProvider {
    http: reqwest::Client,
    endpoint: reqwest::Url,
    client_id: Zeroizing<String>,
    client_secret: Zeroizing<String>,
    cache: Mutex<Cache>,
    ask: TokenAsk,
}
#[derive(Default)]
struct Cache {
    token: Option<CachedToken>,
    failure: Option<(Instant, ProducerTokenError)>,
}
struct CachedToken {
    value: ProducerToken,
    refresh_at: Instant,
    expires_at: u64,
}
#[derive(Deserialize)]
struct Response {
    access_token: String,
    token_type: String,
    expires_in: u64,
}
#[derive(Clone, Copy)]
struct Failure {
    category: &'static str,
    retryable: bool,
}
impl Failure {
    // formal: no decision — Attach the supplied category to a fixed temporary failure.
    fn temporary(category: &'static str) -> Self {
        Self {
            category,
            retryable: true,
        }
    }
    // formal: no decision — Attach the supplied category to a fixed invalid failure.
    fn invalid(category: &'static str) -> Self {
        Self {
            category,
            retryable: false,
        }
    }
    // formal: core — Format the sanitized category and project the classified failure. | producer_oauth_decision::producer_failure
    fn token_error(self) -> ProducerTokenError {
        producer_failure(self.retryable, format!("producer token {}", self.category))
    }
}
impl ClientCredentialsProvider {
    // formal: blocked — Construct the HTTP provider with the supplied scope and credentials. | oauth_boundary::exact_scope_and_token_response_edges
    pub fn new(
        base_url: &reqwest::Url,
        client_id: String,
        client_secret: String,
        scope: ProducerScope,
    ) -> Result<Arc<Self>, String> {
        Self::asking(base_url, client_id, client_secret, scope.into())
    }
    /// The same exchange for a client that asks for something else.
    // formal: blocked — Resolve the token path and construct the no-redirect HTTP client. | oauth_boundary::exact_scope_and_token_response_edges
    pub fn asking(
        base_url: &reqwest::Url,
        client_id: String,
        client_secret: String,
        ask: TokenAsk,
    ) -> Result<Arc<Self>, String> {
        let endpoint = base_url
            .join("/oauth/token")
            .map_err(|_| "invalid producer token origin")?;
        let http = cma_kit_http::outgoing::no_redirect_client()
            .timeout(Duration::from_secs(2))
            .connect_timeout(Duration::from_secs(2))
            .retry(reqwest::retry::never())
            .user_agent(ask.user_agent)
            .build()
            .map_err(|_| "cannot construct producer token client")?;
        Ok(Arc::new(Self {
            http,
            endpoint,
            client_id: Zeroizing::new(client_id),
            client_secret: Zeroizing::new(client_secret),
            cache: Mutex::new(Cache::default()),
            ask,
        }))
    }
    // formal: blocked — Feed clock and token identity observations to oauth_sampled_cache and oauth_sampled_failure. Apply oauth_interrupted_refresh, oauth_attempt_sequence, oauth_cached_error, oauth_retry_base_ms and oauth_cache_success under the async lock. | oauth_boundary::interrupted_refresh_keeps_a_retryable_failure_until_its_deadline
    async fn get(
        &self,
        rejected: Option<&ProducerToken>,
    ) -> Result<ProducerToken, ProducerTokenError> {
        // Hold the async mutex across exchange/backoff: waiters share success AND failure.
        let mut cache = self.cache.lock().await;
        let previous_expiry = cache.token.as_ref().map(|token| token.expires_at);
        if let Some(token) = &cache.token {
            let rejected_current = rejected.is_some_and(|old| Arc::ptr_eq(&old.0, &token.value.0));
            let remaining = token
                .refresh_at
                .saturating_duration_since(Instant::now())
                .as_nanos();
            match oauth_sampled_cache(rejected_current, remaining) {
                CachedTokenAction::Reuse => return Ok(token.value.clone()),
                CachedTokenAction::Evict => cache.token = None,
                CachedTokenAction::Refresh => {}
            }
        }
        let failure = cache.failure.as_ref();
        let remaining = failure.map(|(retry_at, _)| {
            retry_at.saturating_duration_since(Instant::now()).as_nanos()
        });
        if oauth_sampled_failure(remaining) {
            return Err(failure.expect("active failure is cached").1.clone());
        }
        // Cancellation must not cause waiting callers to stampede the endpoint.
        let (delay, interrupted) = oauth_interrupted_refresh();
        cache.failure = Some((Instant::now() + Duration::from_secs(delay), interrupted));
        for attempt in oauth_attempt_sequence() {
            match self.exchange().await {
                Ok(token) => {
                    tracing::info!(
                        category = "oauth_client_credentials",
                        outcome = "success",
                        expires_at = token.expires_at,
                        "{}",
                        self.ask.logged_as
                    );
                    let value = token.value.clone();
                    (cache.token, cache.failure) = oauth_cache_success(token);
                    return Ok(value);
                }
                Err(error) => {
                    if let Some(base) = oauth_retry_base_ms(error.retryable, attempt) {
                        // Stagger retries across replicas.
                        let random = uuid::Uuid::new_v4().as_bytes()[0];
                        tokio::time::sleep(Duration::from_millis(oauth_retry_jitter_ms(
                            base, random,
                        )))
                        .await;
                        continue;
                    }
                    tracing::warn!(
                        category = error.category,
                        outcome = "failure",
                        expires_at = previous_expiry,
                        "{}",
                        self.ask.logged_as
                    );
                    let error = error.token_error();
                    let (delay, cached) = oauth_cached_error(error.clone());
                    cache.failure = Some((Instant::now() + Duration::from_secs(delay), cached));
                    return Err(error);
                }
            }
        }
        unreachable!("bounded exchange always returns on its final attempt")
    }
    // formal: blocked — Send oauth_form over HTTP, decode JSON with the OAuth validators, and apply oauth_exchange_expiry to the sampled clocks. | oauth_boundary::exact_scope_and_token_response_edges
    async fn exchange(&self) -> Result<CachedToken, Failure> {
        let start = Instant::now();
        let wall_start = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let form = oauth_form(
            self.client_id.as_str(), self.client_secret.as_str(),
            self.ask.scope.as_deref(), self.ask.audience.as_deref(),
        );
        let mut response = self
            .http
            .post(self.endpoint.clone())
            .form(&form)
            .send()
            .await
            .map_err(|_| Failure::temporary("transport"))?;
        if let Some((retryable, category)) = oauth_status_refusal(response.status().as_u16()) {
            return Err(Failure {
                category,
                retryable,
            });
        }
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| Failure::temporary("transport"))?
        {
            if !oauth_body_fits(bytes.len(), chunk.len()) {
                return Err(Failure::invalid("response_too_large"));
            }
            bytes.extend_from_slice(&chunk);
        }
        let token: Response =
            serde_json::from_slice(&bytes).map_err(|_| Failure::invalid("malformed_response"))?;
        let value = ProducerToken::new(token.access_token);
        if !oauth_token_valid(
            token.token_type.as_bytes(),
            value.bearer().as_bytes(),
            token.expires_in,
        ) {
            return Err(Failure::invalid("malformed_response"));
        }
        // Divide in milliseconds to preserve the original fractional refresh margin.
        let refresh_window = Duration::from_millis(oauth_refresh_window_ms(token.expires_in));
        let refresh_at = start + refresh_window;
        let expires_at = oauth_exchange_expiry(
            refresh_at.saturating_duration_since(Instant::now()).as_nanos(),
            wall_start,
            token.expires_in,
        ).ok_or_else(|| Failure::invalid("lifetime_too_short"))?;
        Ok(CachedToken {
            value,
            refresh_at,
            expires_at,
        })
    }
}
#[async_trait]
impl ProducerTokenProvider for ClientCredentialsProvider {
    // formal: blocked — Read the process-local token through the async cache. | oauth_boundary::exact_scope_and_token_response_edges
    async fn token(&self) -> Result<ProducerToken, ProducerTokenError> {
        self.get(None).await
    }
    // formal: blocked — Ask the async cache to replace a rejected credential identity. | oauth_boundary::rejected_current_identity_refreshes_once
    async fn rejected(
        &self,
        token: &ProducerToken,
    ) -> Result<Option<ProducerToken>, ProducerTokenError> {
        self.get(Some(token)).await.map(Some)
    }
}
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod test_support;
#[cfg(test)]
mod tests;
