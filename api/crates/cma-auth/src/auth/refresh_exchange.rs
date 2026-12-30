use crate::auth::{
    persistence::{DurableSubjectTokens, SecretValue, SubjectAuthState},
    AuthMode, AuthState,
};
use crate::provider::{
    identity_http::MAX_BYTES,
    identity_throttle::RetryAfter,
    provider_http::{self, EvidenceReadError},
    verification_error::{IncompleteReason, ProviderVerificationError as ProviderError},
};
use layer2_core::StoreError;
use serde::Deserialize;
use std::time::SystemTime;
use tokio::time::{timeout_at, Instant};

pub(super) enum ExchangeError {
    Provider(ProviderError),
    Invalid(StoreError),
}
impl ExchangeError {
    pub(super) fn into_store(self) -> StoreError {
        match self {
            Self::Provider(error) if error.http_retryable() => {
                error.record_unavailable();
                crate::auth::identity_retry::unavailable()
            }
            Self::Provider(_) => {
                StoreError::Unavailable("provider token refresh was not accepted".into())
            }
            Self::Invalid(error) => error,
        }
    }
}
impl From<StoreError> for ExchangeError {
    fn from(error: StoreError) -> Self {
        Self::Invalid(error)
    }
}
#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
}
#[derive(Deserialize)]
struct TokenError {
    error: String,
}

pub(super) async fn run(
    auth: &AuthState,
    state: &SubjectAuthState,
) -> Result<Option<DurableSubjectTokens>, ExchangeError> {
    let Some(refresh_token) = state
        .tokens
        .as_ref()
        .and_then(|tokens| tokens.refresh_token.as_ref())
        .filter(|token| !token.expose().trim().is_empty())
    else {
        return Ok(None);
    };
    let AuthMode::Provider {
        client_id,
        client_secret,
        ..
    } = &auth.mode
    else {
        return Err(StoreError::Unavailable("no refresh provider configured".into()).into());
    };
    let deadline = Instant::now() + crate::auth::identity_retry::DEADLINE;
    let metadata = timeout_at(deadline, auth.verification_metadata_until(deadline))
        .await
        .map_err(|_| ExchangeError::Provider(ProviderError::Transient("timeout")))?
        .map_err(ExchangeError::Provider)?;
    let response = timeout_at(
        deadline,
        auth.http
            .post(&metadata.token_endpoint)
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token.expose()),
                ("client_id", client_id.as_str()),
                ("client_secret", client_secret.as_str()),
            ])
            .send(),
    )
    .await
    .map_err(|_| ExchangeError::Provider(ProviderError::Transient("timeout")))?
    .map_err(|error| ExchangeError::Provider(ProviderError::transport(error)))?;
    let status = response.status();
    match status.as_u16() {
        429 => {
            return Err(ExchangeError::Provider(ProviderError::RateLimited(
                RetryAfter::from_headers(response.headers()),
            )))
        }
        502 | 503 => return Err(ExchangeError::Provider(ProviderError::status(status))),
        400 => {
            let body = timeout_at(deadline, token_error(response))
                .await
                .map_err(|_| incomplete(IncompleteReason::BodyTimeout))??;
            if body.error == "invalid_grant" {
                if let Some(tokens) = &state.tokens {
                    auth.identity_store
                        .invalidate_token(tokens.access_token.expose());
                }
                return Ok(None);
            }
            return Err(
                StoreError::Unavailable("provider token refresh was not accepted".into()).into(),
            );
        }
        _ if !status.is_success() => {
            return Err(
                StoreError::Unavailable("provider token refresh was not accepted".into()).into(),
            )
        }
        _ => {}
    }
    if multipart(response.headers()) {
        return Err(invalid());
    }
    let body: TokenResponse =
        timeout_at(deadline, provider_http::read_evidence(response, MAX_BYTES))
            .await
            .map_err(|_| incomplete(IncompleteReason::BodyTimeout))?
            .map_err(body_error)?;
    if body.access_token.trim().is_empty() {
        return Err(StoreError::Malformed(
            "provider refresh response contains an empty access token".into(),
        )
        .into());
    }
    if body
        .refresh_token
        .as_ref()
        .is_some_and(|value| value.trim().is_empty())
        || body.expires_in == Some(0)
    {
        return Err(StoreError::Malformed(
            "provider refresh response contains unusable token metadata".into(),
        )
        .into());
    }
    let retained_refresh = body
        .refresh_token
        .map(SecretValue::new)
        .or_else(|| state.tokens.as_ref()?.refresh_token.clone());
    let expires_at = super::refreshed_expiry(SystemTime::now(), body.expires_in)?;
    Ok(Some(DurableSubjectTokens {
        access_token: SecretValue::new(body.access_token),
        refresh_token: retained_refresh,
        expires_at,
    }))
}
fn incomplete(reason: IncompleteReason) -> ExchangeError {
    ExchangeError::Provider(ProviderError::Incomplete {
        reason,
        retry_after: None,
    })
}
fn invalid() -> ExchangeError {
    ExchangeError::Invalid(StoreError::Malformed(
        "provider refresh response is invalid".into(),
    ))
}
fn body_error(error: EvidenceReadError) -> ExchangeError {
    match error {
        EvidenceReadError::Timeout => incomplete(IncompleteReason::BodyTimeout),
        EvidenceReadError::Read => incomplete(IncompleteReason::BodyRead),
        _ => invalid(),
    }
}
fn multipart(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get(reqwest::header::CONTENT_TYPE)
        .is_some_and(|value| {
            value
                .to_str()
                .ok()
                .is_none_or(|value| value.trim().to_ascii_lowercase().starts_with("multipart/"))
        })
}
async fn token_error(mut response: reqwest::Response) -> Result<TokenError, ExchangeError> {
    if response.headers().contains_key(reqwest::header::LINK)
        || response
            .headers()
            .contains_key(reqwest::header::CONTENT_RANGE)
        || multipart(response.headers())
        || response
            .content_length()
            .is_some_and(|size| size > MAX_BYTES as u64)
    {
        return Err(invalid());
    }
    let mut bytes = zeroize::Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(|error| {
        incomplete(if error.is_timeout() {
            IncompleteReason::BodyTimeout
        } else {
            IncompleteReason::BodyRead
        })
    })? {
        if bytes.len().saturating_add(chunk.len()) > MAX_BYTES {
            return Err(invalid());
        }
        bytes.reserve_exact(chunk.len());
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}

#[cfg(test)]
#[path = "refresh_exchange_tests.rs"]
mod tests;
