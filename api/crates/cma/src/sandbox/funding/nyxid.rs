//! NyxID #2204 producer transport; no NyxID wire details in lifecycle callers.
use super::*;
use crate::producer_token::{
    oauth::ClientCredentialsProvider, ProducerScope, ProducerTokenError, ProducerTokenProvider,
    StaticTokenProvider,
};
use cma_sandbox_ops::funding::producer_wire::{
    allocation, field, identity, parse_allocation, window,
};
use cma_sandbox_ops::funding_wire_rules::*;
use futures_util::StreamExt;

pub(crate) struct NyxIdFundingProvider {
    config: SandboxBillingConfig,
    http: reqwest::Client,
    tokens: Arc<dyn ProducerTokenProvider>,
}
impl NyxIdFundingProvider {
    pub(crate) fn new(config: SandboxBillingConfig) -> Result<Arc<Self>, String> {
        let http = cma_kit_http::outgoing::no_redirect_client()
            .timeout(Duration::from_secs(5))
            .user_agent("CMA-Sandbox-Funding/1")
            .build()
            .map_err(|_| "cannot construct funding HTTP client".to_string())?;
        let tokens: Arc<dyn ProducerTokenProvider> = match &config.client_credentials {
            Some((id, secret)) => {
                let read = |key| {
                    std::env::var(key)
                        .ok()
                        .filter(|value| !value.trim().is_empty())
                        .ok_or_else(|| {
                            "producer client credentials reference is unavailable".to_string()
                        })
                };
                ClientCredentialsProvider::new(
                    &config.base_url,
                    read(id)?,
                    read(secret)?,
                    ProducerScope::Funding,
                )?
            }
            None => Arc::new(StaticTokenProvider(config.credential_ref.clone())),
        };
        Ok(Arc::new(Self {
            config,
            http,
            tokens,
        }))
    }
    fn funding_token_error(error: ProducerTokenError) -> FundingError {
        match error {
            ProducerTokenError::Retryable(detail) => FundingError::Retryable(detail),
            ProducerTokenError::Invalid(detail) => FundingError::Invalid(detail),
        }
    }

    async fn send(
        &self,
        method: reqwest::Method,
        path: &[&str],
        body: Option<serde_json::Value>,
    ) -> Result<serde_json::Value, FundingError> {
        let credential = self
            .tokens
            .token()
            .await
            .map_err(Self::funding_token_error)?;
        let mut url = self.config.base_url.clone();
        url.path_segments_mut()
            .map_err(|_| FundingError::Invalid("producer URL is invalid".into()))?
            .pop_if_empty()
            .extend(path);
        let mut request = self
            .http
            .request(method, url)
            .header(reqwest::header::ACCEPT, "application/json");
        // NyxID establishes the producer from its verified SA JWT. This local
        // identity reference is validated as configuration, never an authority header.
        if let Some(body) = body {
            let bytes = serde_json::to_vec(&body)
                .map_err(|_| FundingError::Invalid("cannot encode funding payload".into()))?;
            if !producer_payload_fits(0, bytes.len()) {
                return Err(FundingError::Invalid(
                    "funding payload exceeds 512 KiB".into(),
                ));
            }
            request = request
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(bytes);
        }
        // JSON is serialized once. Replays retain every durable idempotency identity.
        let retry = request
            .try_clone()
            .ok_or_else(|| FundingError::Invalid("funding request cannot be replayed".into()))?;
        let transport_error =
            |_| FundingError::Retryable("producer request timed out or transport failed".into());
        // reqwest appends headers: clone before authentication so a replay carries
        // exactly one Authorization value, belonging to the refreshed token.
        let mut response = request
            .bearer_auth(credential.bearer())
            .send()
            .await
            .map_err(transport_error)?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            if let Some(token) = self
                .tokens
                .rejected(&credential)
                .await
                .map_err(Self::funding_token_error)?
            {
                drop(response);
                response = retry
                    .bearer_auth(token.bearer())
                    .send()
                    .await
                    .map_err(transport_error)?;
            }
        }
        let status = response.status();
        let retry_after = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.parse::<u64>().ok().or_else(|| {
                    httpdate::parse_http_date(v).ok().map(|at| {
                        at.duration_since(SystemTime::now())
                            .unwrap_or_default()
                            .as_secs()
                    })
                })
            });
        let retry_after = producer_retry_after(retry_after);
        let mut stream = response.bytes_stream();
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk
                .map_err(|_| FundingError::Retryable("producer response interrupted".into()))?;
            if !producer_payload_fits(bytes.len(), chunk.len()) {
                return Err(FundingError::Invalid(
                    "producer response exceeds 512 KiB".into(),
                ));
            }
            bytes.extend_from_slice(&chunk);
        }
        let value = serde_json::from_slice::<serde_json::Value>(&bytes);
        // Match only the documented machine error code. Arbitrary upstream text,
        // including plain-text body rejections, must never reach durable status/logs.
        let code = value.as_ref().ok().and_then(|v| v["error"].as_str());
        let cause = producer_response_class(
            status.as_u16(),
            path == ["quotes"],
            code,
            value.as_ref().is_ok_and(|v| v["error_code"] == 11302),
            value.as_ref().ok().and_then(|v| v["message"].as_str()),
        );
        let detail = || format!("producer HTTP {}", status.as_u16());
        match cause {
            ProducerResponseClass::Success => value
                .map_err(|_| FundingError::Invalid("producer response is not valid JSON".into())),
            ProducerResponseClass::NotEnrolled => Err(FundingError::NotEnrolled),
            ProducerResponseClass::NotFound => Err(FundingError::NotFound),
            ProducerResponseClass::RateLimited => Err(FundingError::RateLimited(retry_after)),
            ProducerResponseClass::DependencyUnavailable => Err(FundingError::Retryable(
                "producer funding dependency unavailable".into(),
            )),
            ProducerResponseClass::Unfunded => Err(FundingError::Unfunded(detail())),
            ProducerResponseClass::Invalid => Err(FundingError::Invalid(detail())),
            ProducerResponseClass::Retryable => Err(FundingError::Retryable(detail())),
        }
    }
}

#[async_trait]
impl FundingProvider for NyxIdFundingProvider {
    async fn quote(&self, request: QuoteRequest) -> Result<FundingQuote, FundingError> {
        let value = self.send(reqwest::Method::POST,&["quotes"],Some(serde_json::json!({
            "owner_id":request.owner_id,"sandbox_id":request.sandbox_id,"allocation":allocation(&request.allocation)}))).await?;
        let accept_before = layer2_core::seconds_from_rfc3339(&field(&value, "accept_before")?)
            .ok_or_else(|| FundingError::Invalid("invalid quote expiry".into()))?;
        Ok(FundingQuote {
            quote_id: identity(&value, "quote_id")?,
            owner_id: identity(&value, "owner_id")?,
            sandbox_id: field(&value, "sandbox_id")?,
            maximum_allocation: parse_allocation(&value["maximum_allocation"])?,
            accept_before,
            receipt: value,
        })
    }
    async fn reserve(&self, request: ReserveRequest) -> Result<FundingWindow, FundingError> {
        window(self.send(reqwest::Method::POST,&["windows"],Some(serde_json::json!({
            "request_id":request.request_id,"quote_id":request.quote_id,"owner_id":request.owner_id,"sandbox_id":request.sandbox_id,
            "runtime_generation":request.runtime_generation,"operation_id":request.operation_id,"previous_window_id":request.previous_window_id,
            "seconds":request.seconds,"allocation":allocation(&request.allocation)}))).await?)
    }
    async fn recover(&self, request_id: &str) -> Result<Option<FundingWindow>, FundingError> {
        match self
            .send(reqwest::Method::GET, &["receipts", request_id], None)
            .await
        {
            Ok(value) => Ok(Some(window(value)?)),
            Err(FundingError::NotFound) => Ok(None),
            Err(error) => Err(error),
        }
    }
    async fn settle(&self, request: EvidenceRequest) -> Result<(), FundingError> {
        let intervals: Vec<_> = request.intervals.iter().map(|i| serde_json::json!({
            "revision":i.revision,"started_at":i.started_at,"ended_at":i.ended_at,"allocation":allocation(&i.allocation),
            "quantity":{"cpu_millis_seconds":i.quantity.cpu_millis_seconds,"memory_mib_seconds":i.quantity.memory_mib_seconds,"disk_gib_seconds":i.quantity.disk_gib_seconds}
        })).collect();
        let value = self.send(reqwest::Method::POST,&["windows",&request.window_id,"evidence"],Some(serde_json::json!({
            "owner_id":request.owner_id,"sandbox_id":request.sandbox_id,"runtime_generation":request.runtime_generation,"intervals":intervals}))).await?;
        if !producer_evidence_ack(
            value["evidence_accepted"] == true,
            value["window_id"] == request.window_id,
            value["owner_id"] == request.owner_id,
            value["sandbox_id"] == request.sandbox_id,
            value["runtime_generation"] == request.runtime_generation,
        ) {
            return Err(FundingError::Invalid(
                "evidence acknowledgement differs from the funded window".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod token_tests;
