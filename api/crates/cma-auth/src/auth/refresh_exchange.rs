use crate::auth::{
    persistence::{DurableSubjectTokens, SecretValue, SubjectAuthState},
    AuthMode, AuthState,
};
use crate::person_access::{token_evidence, HandleAnswer, Renewal};
use crate::provider::{
    identity_http::MAX_BYTES,
    identity_throttle::RetryAfter,
    provider_http::{self, EvidenceReadError},
    verification_error::{IncompleteReason, ProviderVerificationError as ProviderError},
};
use crate::AccessHandle;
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

#[derive(Clone, Copy)]
enum Grant<'a> {
    SignIn(&'a SecretValue),
    Handle(&'a AccessHandle),
}

// formal: core — Select the credential from the generation held by the refresh lease. | person_access::renewal
pub(super) async fn run(
    auth: &AuthState,
    state: &SubjectAuthState,
) -> Result<Option<DurableSubjectTokens>, ExchangeError> {
    let grant = match state.renewal() {
        Renewal::Absent => return Ok(None),
        Renewal::SignIn => Grant::SignIn(
            state
                .tokens
                .as_ref()
                .and_then(|tokens| tokens.refresh_token.as_ref())
                .ok_or_else(invalid)?,
        ),
        Renewal::Handle => Grant::Handle(state.access_handle.as_ref().ok_or_else(invalid)?),
    };
    let result = exchange(auth, grant).await?;
    if result.is_none() {
        if let Some(tokens) = &state.tokens {
            auth.identity_store
                .invalidate_token(tokens.access_token.expose());
        }
    }
    Ok(result)
}

// formal: core — Send the selected grant under the provider deadline and route binding replies to the handle rule. | person_access::handle_answer
async fn exchange(
    auth: &AuthState,
    grant: Grant<'_>,
) -> Result<Option<DurableSubjectTokens>, ExchangeError> {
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
    let request = match grant {
        Grant::SignIn(refresh_token) => auth.http.post(&metadata.token_endpoint).form(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh_token.expose()),
            ("client_id", client_id.as_str()),
            ("client_secret", client_secret.as_str()),
        ]),
        Grant::Handle(handle) => {
            let endpoint = reqwest::Url::parse(&metadata.token_endpoint).map_err(|_| invalid())?;
            let proof = crate::auth::person_access::proof::sign(
                &handle.signing_key,
                &reqwest::Method::POST,
                &endpoint,
            )?;
            auth.http
                .post(auth.transport_url(endpoint.as_str()))
                .basic_auth(client_id, Some(client_secret))
                .header("DPoP", proof)
                .form(&[
                    (
                        "grant_type",
                        "urn:ietf:params:oauth:grant-type:token-exchange",
                    ),
                    (
                        "subject_token_type",
                        "urn:nyxid:params:oauth:token-type:binding-id",
                    ),
                    ("subject_token", handle.binding_id.expose()),
                ])
        }
    };
    let response = timeout_at(deadline, request.send())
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
        _ => {}
    }
    let refresh_token = match grant {
        Grant::Handle(_) => return binding_response(auth, response, deadline).await,
        Grant::SignIn(token) => token,
    };
    match status.as_u16() {
        400 => {
            let bytes = timeout_at(deadline, bounded_body(response))
                .await
                .map_err(|_| incomplete(IncompleteReason::BodyTimeout))??;
            let body: TokenError = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            if body.error == "invalid_grant" {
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
        .unwrap_or_else(|| refresh_token.clone());
    let expires_at = super::refreshed_expiry(SystemTime::now(), body.expires_in)?;
    Ok(Some(DurableSubjectTokens {
        access_token: SecretValue::new(body.access_token),
        refresh_token: Some(retained_refresh),
        expires_at,
    }))
}

#[derive(Deserialize)]
struct BindingResponse {
    access_token: Option<String>,
    token_type: Option<String>,
    issued_token_type: Option<String>,
    expires_in: Option<u64>,
    refresh_token: Option<serde::de::IgnoredAny>,
    error: Option<String>,
}

// formal: blocked — Read the selected reply under the deadline and observe a refusal before returning. | async, HTTP | Decided by access_offer::offer_step and access_offer::refusal_answer. | auth::refresh::exchange::handle_tests::contradictory_application_refusal_during_renewal_keeps_the_offer_and_handle
async fn binding_response(
    auth: &AuthState,
    response: reqwest::Response,
    deadline: Instant,
) -> Result<Option<DurableSubjectTokens>, ExchangeError> {
    let status = response.status().as_u16();
    let unclear = || ExchangeError::Invalid(crate::auth::identity_retry::unavailable());
    use crate::access_offer::{offer_step, Endpoint, OfferEvent, OfferStep};
    let action = offer_step(OfferEvent::Status(Endpoint::Renewal, status));
    if let OfferStep::StatusOnly(answer) = action {
        auth.access_offer.observe(answer);
        return Err(unclear());
    }
    let mut body = {
        let read = timeout_at(deadline, bounded_body(response)).await;
        let first = read
            .as_ref()
            .ok()
            .and_then(|body| body.as_ref().ok())
            .and_then(|bytes| bytes.trim_ascii_start().first().copied());
        let step = offer_step(OfferEvent::RenewalBody {
            timed_out: read.is_err(),
            provider_error: matches!(&read, Ok(Err(ExchangeError::Provider(_)))),
            first,
        });
        let bytes = match (step, read) {
            (OfferStep::Timeout, _) => return Err(incomplete(IncompleteReason::BodyTimeout)),
            (OfferStep::ProviderError, Ok(Err(error))) => return Err(error),
            (OfferStep::Permit, Ok(Ok(bytes))) => bytes,
            _ => return Err(unclear()),
        };
        if action == OfferStep::ReadRefusal {
            let answer = crate::auth::person_access::read_refusal(status, &bytes, false)
                .ok_or_else(unclear)?;
            auth.access_offer.observe(answer);
            return Err(unclear());
        }
        serde_json::from_slice::<BindingResponse>(&bytes).map_err(|_| unclear())?
    };
    let access = body.access_token.take().map(SecretValue::new);
    let evidence = binding_token_evidence(status, &body, access.as_ref());
    let OfferStep::Handle(answer) = offer_step(OfferEvent::Renewed {
        status,
        code: body.error.as_deref(),
        token: evidence,
    }) else {
        return Err(unclear());
    };
    match answer {
        HandleAnswer::Token => Ok(Some(DurableSubjectTokens {
            access_token: access.ok_or_else(unclear)?,
            expires_at: super::refreshed_expiry(SystemTime::now(), body.expires_in)?,
            refresh_token: None,
        })),
        HandleAnswer::Ended => Ok(None),
        HandleAnswer::Unclear => Err(unclear()),
    }
}

// formal: core — Preserve the presence and validity of each decoded token field. | person_access::token_evidence
fn binding_token_evidence(
    status: u16,
    body: &BindingResponse,
    access: Option<&SecretValue>,
) -> bool {
    token_evidence(
        status,
        access.map(|value| {
            !value.expose().is_empty() && value.expose().bytes().all(|b| b.is_ascii_graphic())
        }),
        body.token_type
            .as_deref()
            .map(|t| t.eq_ignore_ascii_case("Bearer")),
        body.issued_token_type
            .as_deref()
            .map(|t| t == "urn:ietf:params:oauth:token-type:access_token"),
        body.expires_in,
        body.refresh_token.is_some(),
    )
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
// formal: blocked — Check the renewal headers and read each permitted chunk through the end of the reply. | async, HTTP | Decided by access_offer::offer_step. | auth::refresh::exchange::handle_tests::interrupted_response_with_a_complete_json_prefix_keeps_renewal_due
async fn bounded_body(
    mut response: reqwest::Response,
) -> Result<zeroize::Zeroizing<Vec<u8>>, ExchangeError> {
    use crate::access_offer::{offer_step, OfferEvent, OfferStep};
    const _: () = assert!(MAX_BYTES == 65_536);
    let range = response
        .headers()
        .contains_key(reqwest::header::CONTENT_RANGE);
    let link = response.headers().contains_key(reqwest::header::LINK);
    let multipart = multipart(response.headers());
    let length = response.content_length();
    let fits = |buffered, incoming| {
        offer_step(OfferEvent::Buffer {
            renewal: true,
            length,
            range,
            link,
            multipart,
            buffered,
            incoming,
        }) == OfferStep::Permit
    };
    if !fits(0, 0) {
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
        if !fits(bytes.len(), chunk.len()) {
            return Err(invalid());
        }
        bytes.reserve_exact(chunk.len());
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
#[path = "refresh_exchange_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "handle_exchange_tests.rs"]
mod handle_tests;
