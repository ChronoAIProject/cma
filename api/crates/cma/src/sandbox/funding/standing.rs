//! C4 transport and lease decoding under one end-to-end read budget.
use crate::{
    config::SandboxFinancialConfig,
    producer_token::{ProducerScope, ProducerTokenProvider},
};
use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use super::{
    nyxid::NyxIdFundingProvider,
    standing_wire::{Decimal, Observation, OwnerRef, StandingError, Validation},
};

const BUDGET: Duration = Duration::from_secs(2);
const MAX_BODY: usize = 32 * 1024;

pub(super) struct StandingClient {
    config: SandboxFinancialConfig,
    http: reqwest::Client,
    producer: Arc<dyn ProducerTokenProvider>,
}

impl StandingClient {
    pub(super) fn new(config: SandboxFinancialConfig) -> Result<Self, String> {
        let producer = NyxIdFundingProvider::producer(&config.producer, ProducerScope::Standing)?;
        Self::with_producer(config, producer)
    }

    pub(super) fn with_producer(
        config: SandboxFinancialConfig,
        producer: Arc<dyn ProducerTokenProvider>,
    ) -> Result<Self, String> {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|_| "could not construct Sandbox standing HTTP client")?;
        Ok(Self {
            config,
            http,
            producer,
        })
    }

    pub(super) async fn read(
        &self,
        owner: &OwnerRef,
        minimum_revision: Option<Decimal>,
    ) -> Result<Observation, StandingError> {
        tokio::time::timeout(BUDGET, self.read_once(owner, minimum_revision))
            .await
            .map_err(|_| StandingError::Unavailable)?
    }

    async fn read_once(
        &self,
        owner: &OwnerRef,
        minimum_revision: Option<Decimal>,
    ) -> Result<Observation, StandingError> {
        let mut url = self
            .config
            .producer
            .base_url
            .join("account-standing")
            .map_err(|_| StandingError::Invalid)?;
        url.query_pairs_mut()
            .append_pair("owner_issuer", &owner.issuer)
            .append_pair("owner_subject", &owner.subject)
            .append_pair("owner_kind", owner.kind.as_str());
        if let Some(minimum) = minimum_revision {
            url.query_pairs_mut()
                .append_pair("min_standing_revision", &minimum.0.to_string());
        }
        let bearer = self
            .producer
            .token()
            .await
            .map_err(|_| StandingError::Unavailable)?;
        let request = || {
            self.http
                .get(url.clone())
                .header(reqwest::header::ACCEPT, "application/json")
                .header(reqwest::header::CACHE_CONTROL, "no-store")
        };
        let mut response = request()
            .bearer_auth(bearer.bearer())
            .send()
            .await
            .map_err(|_| StandingError::Unavailable)?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            let refreshed = self
                .producer
                .rejected(&bearer)
                .await
                .map_err(|_| StandingError::Unavailable)?
                .ok_or(StandingError::Unavailable)?;
            drop(response);
            response = request()
                .bearer_auth(refreshed.bearer())
                .send()
                .await
                .map_err(|_| StandingError::Unavailable)?;
        }
        if response.status() != reqwest::StatusCode::OK
            || response.headers().contains_key(reqwest::header::ETAG)
            || response.headers().contains_key(reqwest::header::AGE)
            || !response
                .headers()
                .get(reqwest::header::CACHE_CONTROL)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| {
                    value
                        .split(',')
                        .any(|part| part.trim().eq_ignore_ascii_case("no-store"))
                })
            || !response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.split(';').next())
                .is_some_and(|value| value.trim().eq_ignore_ascii_case("application/json"))
        {
            return Err(StandingError::Unavailable);
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| StandingError::Unavailable)?
        {
            if bytes.len().saturating_add(chunk.len()) > MAX_BODY {
                return Err(StandingError::Invalid);
            }
            bytes.extend_from_slice(&chunk);
        }
        Validation {
            owner,
            checkout_base: &self.config.checkout_base,
            return_url: &self.config.return_url,
            minimum_revision,
            wall_ms: wall_ms()?,
            monotonic: Instant::now(),
        }
        .decode(&bytes)
    }
}

pub(super) fn wall_ms() -> Result<u64, StandingError> {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| StandingError::Unavailable)?;
    u64::try_from(elapsed.as_millis()).map_err(|_| StandingError::Unavailable)
}
