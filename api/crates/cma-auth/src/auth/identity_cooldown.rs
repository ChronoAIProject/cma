//! Per-process negative provider backoff. Successful identity evidence is never cached.

#[cfg(test)]
use std::sync::Arc;
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
};

use tokio::time::Instant;

use super::{
    identity_flight::TokenHash, identity_throttle::RetryAfter, verification_diagnostics::Endpoint,
    verification_error::ProviderVerificationError as Error, AuthMode, AuthState,
};

const MAX_SCOPES: usize = 1024;

#[derive(Hash, PartialEq, Eq)]
struct Scope {
    provider: String,
    client: String,
    credential: TokenHash,
    endpoint: String,
    kind: &'static str,
}

pub(super) struct Cooldowns {
    active: AtomicUsize,
    entries: Mutex<HashMap<Scope, RetryAfter>>,
    capacity: usize,
}

impl Default for Cooldowns {
    fn default() -> Self {
        Self {
            active: AtomicUsize::new(0),
            entries: Mutex::new(HashMap::new()),
            capacity: MAX_SCOPES,
        }
    }
}

impl Cooldowns {
    fn has_active(&self) -> bool {
        self.active.load(Ordering::Acquire) > 0 || self.capacity == 0
    }

    fn check(&self, scope: &Scope, endpoint: Endpoint) -> Result<(), Error> {
        let mut entries = self.entries.lock().expect("identity cooldown map");
        // Keep unexpired provider backoffs and never evict a live backoff just
        // to admit another credential.
        entries.retain(|_, hint| !hint.remaining().is_zero());
        self.active.store(entries.len(), Ordering::Release);
        if let Some(&backoff) = entries.get(scope) {
            metrics::counter!(
                "cma_identity_cooldown_hits_total",
                "endpoint" => endpoint.label()
            )
            .increment(1);
            return Err(Error::RateLimited(backoff));
        }
        if entries.len() >= self.capacity {
            return Err(Error::Unavailable(
                "identity cooldown capacity exhausted".into(),
            ));
        }
        Ok(())
    }

    fn record(&self, scope: Scope, backoff: RetryAfter) {
        if backoff.remaining().is_zero() {
            return;
        }
        let mut entries = self.entries.lock().expect("identity cooldown map");
        entries.retain(|_, hint| !hint.remaining().is_zero());
        if let Some(existing) = entries.get_mut(&scope) {
            if existing.remaining() < backoff.remaining() {
                *existing = backoff;
            }
        } else if entries.len() < self.capacity {
            entries.insert(scope, backoff);
        }
        self.active.store(entries.len(), Ordering::Release);
    }
}

pub(super) async fn json(
    auth: &AuthState,
    credential: &str,
    url: &str,
    endpoint: Endpoint,
    request: reqwest::RequestBuilder,
    deadline: Instant,
) -> Result<serde_json::Value, Error> {
    let AuthMode::Provider {
        base_url,
        client_id,
        ..
    } = &auth.mode
    else {
        return Err(Error::Unavailable(
            "no identity provider is configured".into(),
        ));
    };
    let mut cached_scope = None;
    if auth.identity_cooldowns.has_active() {
        let scope = Scope {
            provider: base_url.clone(),
            client: client_id.clone(),
            credential: auth.identity_store.key(credential),
            endpoint: url.to_owned(),
            kind: endpoint.label(),
        };
        auth.identity_cooldowns.check(&scope, endpoint)?;
        cached_scope = Some(scope);
    }
    // Never hold the cooldown lock across network I/O so concurrent uncoalesced
    // callers for the same credential are not serialized head-of-line.
    let result = super::identity_http::json(request, deadline, endpoint).await;
    if let Err(Error::RateLimited(backoff)) = &result {
        let scope = cached_scope.unwrap_or_else(|| Scope {
            provider: base_url.clone(),
            client: client_id.clone(),
            credential: auth.identity_store.key(credential),
            endpoint: url.to_owned(),
            kind: endpoint.label(),
        });
        auth.identity_cooldowns.record(scope, *backoff);
    }
    result
}

#[cfg(test)]
#[path = "identity_cooldown_tests.rs"]
mod tests;
