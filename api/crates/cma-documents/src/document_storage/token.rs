//! Cancellation-independent, single-flight machine token refresh.
use super::{bounded, DocumentError, REQUEST_TIMEOUT};
use reqwest::Client;
use serde::Deserialize;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{watch, Mutex},
    time::Instant,
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TokenGeneration(u64);

type TokenResult = Result<(Zeroizing<String>, TokenGeneration), DocumentError>;
type Refresh = watch::Receiver<Option<TokenResult>>;

#[derive(Clone)]
pub(crate) struct StorageToken {
    http: Client,
    endpoint: url::Url,
    client_id: Arc<str>,
    client_secret: Arc<Zeroizing<String>>,
    scope: &'static str,
    pub(super) state: Arc<Mutex<State>>,
    pub(super) jitter: fn(Duration) -> Duration,
}

pub(super) struct State {
    pub(super) cached: Option<CachedToken>,
    flight: Option<Refresh>,
    pub(super) retry_at: Instant,
    failures: u32,
    generation: u64,
}

pub(super) struct CachedToken {
    value: Zeroizing<String>,
    generation: TokenGeneration,
    expires: Instant,
    lifetime: Duration,
}

impl StorageToken {
    // formal: no decision — Build the token endpoint and initialize the cache with the supplied client and credentials.
    pub(crate) fn new(
        http: Client,
        mut origin: url::Url,
        client_id: String,
        client_secret: Zeroizing<String>,
        scope: &'static str,
    ) -> Self {
        origin.set_path("/oauth/token");
        Self {
            http,
            endpoint: origin,
            client_id: client_id.into(),
            client_secret: Arc::new(client_secret),
            scope,
            state: Arc::new(Mutex::new(State {
                cached: None,
                flight: None,
                retry_at: Instant::now(),
                failures: 0,
                generation: 0,
            })),
            jitter,
        }
    }

    /// The enclosing object operation bounds each caller's lock and flight wait.
    // formal: blocked — tokio::sync::Mutex and watch coordinate the cache and single flight. Instant supplies the clock observations. evict_token and storage_cache_decision cover generation rejection, the sixty-second margin, and refresh admission.
    pub(crate) async fn current(&self, rejected: Option<TokenGeneration>) -> TokenResult {
        let mut state = self.state.lock().await;
        if crate::rules::evict_token(
            state.cached.as_ref().map(|token| token.generation.0),
            rejected.map(|generation| generation.0),
        ) {
            state.cached = None;
        }
        let now = Instant::now();
        let remaining = state
            .cached
            .as_ref()
            .map(|token| token.expires.saturating_duration_since(now).as_nanos());
        let lifetime = state
            .cached
            .as_ref()
            .map_or(0, |token| token.lifetime.as_secs());
        let (usable, start) = crate::rules::storage_cache_decision(
            remaining,
            lifetime,
            state.flight.is_some(),
            now.cmp(&state.retry_at),
        )?;
        let value = if usable {
            let token = state.cached.as_ref().ok_or(DocumentError::Unavailable)?;
            Some((token.value.clone(), token.generation))
        } else {
            None
        };
        if start {
            self.start(&mut state);
        }
        if let Some(value) = value {
            return Ok(value);
        }
        let mut refresh = state.flight.as_ref().unwrap().clone();
        drop(state);
        let result = refresh
            .wait_for(|result| result.is_some())
            .await
            .map_err(|_| DocumentError::Unavailable)?;
        result.as_ref().unwrap().clone()
    }

    // formal: blocked — tokio::spawn, timeout, Mutex and watch::Sender coordinate exchange, cache publication and waiters. token_refresh_outcome fixes the replacement, generation, failure count and base delay before the clock and jitter are applied.
    fn start(&self, state: &mut State) {
        let (sender, receiver) = watch::channel(None);
        state.flight = Some(receiver);
        let token = self.clone();
        // No caller owns this task. In particular, cancellation of the first
        // waiter must neither cancel HTTP nor let another POST start in parallel.
        tokio::spawn(async move {
            let result = tokio::time::timeout(REQUEST_TIMEOUT, token.exchange())
                .await
                .unwrap_or(Err(DocumentError::Unavailable));
            let mut state = token.state.lock().await;
            use crate::rules::TokenRefresh;
            let result =
                match crate::rules::token_refresh_outcome(result, state.generation, state.failures)
                {
                    TokenRefresh::Replace {
                        value: (value, lifetime),
                        generation,
                        failures,
                    } => {
                        state.generation = generation;
                        let generation = TokenGeneration(generation);
                        state.cached = Some(CachedToken {
                            value: value.clone(),
                            generation,
                            expires: Instant::now() + lifetime,
                            lifetime,
                        });
                        state.failures = failures;
                        state.retry_at = Instant::now();
                        Ok((value, generation))
                    }
                    TokenRefresh::Keep {
                        error,
                        failures,
                        delay_seconds,
                    } => {
                        state.failures = failures;
                        state.retry_at =
                            Instant::now() + (token.jitter)(Duration::from_secs(delay_seconds));
                        Err(error)
                    }
                };
            state.flight = None;
            sender.send_replace(Some(result));
        });
    }

    // formal: blocked — reqwest returns the status and bounded body, and serde_json::from_slice decodes token and expiry. storage_http_success and token_reply check the exact status, token byte length and lifetime bounds.
    async fn exchange(&self) -> Result<(Zeroizing<String>, Duration), DocumentError> {
        let response = self
            .http
            .post(self.endpoint.clone())
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", self.client_id.as_ref()),
                ("client_secret", self.client_secret.as_str()),
                ("scope", self.scope),
            ])
            .send()
            .await
            .map_err(|_| DocumentError::Unavailable)?;
        if !crate::rules::storage_http_success(response.status().as_u16()) {
            return Err(DocumentError::Unavailable);
        }
        let bytes = bounded(response, 16 * 1024).await?;
        let auth: TokenReply =
            serde_json::from_slice(&bytes).map_err(|_| DocumentError::Unavailable)?;
        crate::rules::token_reply(&auth.access_token, auth.expires_in)?;
        Ok((
            Zeroizing::new(auth.access_token),
            Duration::from_secs(auth.expires_in),
        ))
    }
}

#[derive(Deserialize)]
struct TokenReply {
    access_token: String,
    expires_in: u64,
}

// Match background work's equal jitter: [75%, 100%] of the bounded delay.
// formal: blocked — Uuid::new_v4 supplies the random sample and Duration::as_millis supplies the delay. jitter_millis and retry_jitter prove narrowing and the resulting bounds and exact reduction.
fn jitter(delay: Duration) -> Duration {
    let millis = crate::rules::jitter_millis(delay.as_millis());
    let random = uuid::Uuid::new_v4().as_u128() as u64;
    Duration::from_millis(crate::rules::retry_jitter(millis, random))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document_storage::test_support::Peer;
    use serde_json::json;

    #[tokio::test]
    async fn refresh_generation_overflow_keeps_cache_and_clears_flight() {
        let mut peer = Peer::start().await;
        let mut token = StorageToken::new(
            Client::new(),
            peer.origin.parse().unwrap(),
            "fixture".into(),
            Zeroizing::new("fixture-secret".into()),
            "storage:read",
        );
        token.jitter = |delay| delay;
        let initial = tokio::spawn({
            let token = token.clone();
            async move { token.current(None).await }
        });
        peer.next()
            .await
            .json(json!({"access_token":"original", "expires_in":3600}));
        assert_eq!(initial.await.unwrap().unwrap().0.as_str(), "original");

        let mut flight = {
            let mut state = token.state.lock().await;
            state.generation = u64::MAX;
            state.cached.as_mut().unwrap().generation = TokenGeneration(u64::MAX);
            token.start(&mut state);
            state.flight.as_ref().unwrap().clone()
        };
        let request = peer.next().await;
        let before = Instant::now();
        request.json(json!({"access_token":"replacement", "expires_in":3600}));
        assert!(matches!(
            &*flight.wait_for(Option::is_some).await.unwrap(),
            Some(Err(DocumentError::Unavailable))
        ));
        let state = token.state.lock().await;
        assert!(state.flight.is_none());
        assert_eq!(state.generation, u64::MAX);
        assert_eq!(state.failures, 1);
        assert!(state.retry_at >= before + Duration::from_secs(2));
        assert_eq!(state.cached.as_ref().unwrap().value.as_str(), "original");
    }
}
