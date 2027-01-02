use crate::access_renewal::{
    exchange_step, renewal_step, ExchangePoint, ExchangeStep, RenewalPoint, RenewalStep,
};
use crate::auth::{
    persistence::{DurableSubjectTokens, SecretValue, SubjectAuthState},
    AuthMode, AuthState,
};
use crate::person_access::{HandleAnswer, Renewal};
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

// formal: blocked — Exchange the selected grant before invalidating the previous credential on a terminal reply. | async, HTTP | Decided by access_renewal::renewal_source and access_renewal::renewal_step. | auth::person_access::tests::renewal_tests::a_terminal_reply_invalidates_before_the_reread_and_a_failure_releases_before_adoption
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
    let step = renewal_step(RenewalPoint::Resolve {
        ended: result.is_none(),
        token: state.tokens.is_some(),
    });
    if let Some(tokens) = state
        .tokens
        .as_ref()
        .filter(|_| step == RenewalStep::Invalidate)
    {
        auth.identity_store
            .invalidate_token(tokens.access_token.expose());
    }
    Ok(result)
}

// formal: blocked — Discover the endpoint before sending the grant and reading the body under one deadline. | async, HTTP | Decided by access_renewal::exchange_step. | auth::person_access::tests::renewal_tests::discovery_precedes_each_grant_and_consumes_the_token_body_budget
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
    let declined = || {
        ExchangeError::Invalid(StoreError::Unavailable(
            "provider token refresh was not accepted".into(),
        ))
    };
    match exchange_step(ExchangePoint::Response {
        status: status.as_u16(),
        handle: matches!(grant, Grant::Handle(_)),
    }) {
        ExchangeStep::Limited => {
            return Err(ExchangeError::Provider(ProviderError::RateLimited(
                RetryAfter::from_headers(response.headers()),
            )))
        }
        ExchangeStep::Transient => {
            return Err(ExchangeError::Provider(ProviderError::status(status)))
        }
        ExchangeStep::Handle => return binding_response(auth, response, deadline).await,
        ExchangeStep::ReadError => {
            let bytes = timeout_at(deadline, bounded_body(response))
                .await
                .map_err(|_| incomplete(IncompleteReason::BodyTimeout))??;
            let body: TokenError = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
            return match exchange_step(ExchangePoint::Refusal {
                invalid_grant: body.error == "invalid_grant",
            }) {
                ExchangeStep::End => Ok(None),
                _ => Err(declined()),
            };
        }
        ExchangeStep::CheckHeader => {
            if multipart(response.headers()) {
                return Err(invalid());
            }
        }
        _ => return Err(declined()),
    }
    let body: TokenResponse =
        timeout_at(deadline, provider_http::read_evidence(response, MAX_BYTES))
            .await
            .map_err(|_| incomplete(IncompleteReason::BodyTimeout))?
            .map_err(body_error)?;
    let retained_refresh = match exchange_step(ExchangePoint::Token {
        access_blank: body.access_token.trim().is_empty(),
        refresh_blank: body
            .refresh_token
            .as_ref()
            .is_some_and(|value| value.trim().is_empty()),
        zero_lifetime: body.expires_in == Some(0),
        refresh: body.refresh_token.is_some(),
    }) {
        ExchangeStep::EmptyAccess => {
            return Err(StoreError::Malformed(
                "provider refresh response contains an empty access token".into(),
            )
            .into())
        }
        ExchangeStep::Unusable => {
            return Err(StoreError::Malformed(
                "provider refresh response contains unusable token metadata".into(),
            )
            .into())
        }
        ExchangeStep::Replace => SecretValue::new(body.refresh_token.ok_or_else(invalid)?),
        ExchangeStep::Retain => match grant {
            Grant::SignIn(token) => token.clone(),
            Grant::Handle(_) => return Err(invalid()),
        },
        _ => return Err(invalid()),
    };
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

// formal: blocked — Read the selected reply under the deadline, decode the object and record a refusal before returning. | async, HTTP and JSON | Decided by access_offer::offer_step and access_offer::refusal_answer with access_renewal::binding_evidence, access_publication::binding_bytes_are_graphic and access_publication::binding_type_is_bearer. See auth::refresh::exchange::handle_tests::renewal_checks_the_exact_bearer_type_and_graphic_token_bytes. | auth::refresh::exchange::handle_tests::contradictory_application_refusal_during_renewal_keeps_the_offer_and_handle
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

// formal: core — Keep field presence on a refusal and check success with access_publication::binding_bytes_are_graphic and access_publication::binding_type_is_bearer. | access_renewal::binding_evidence
fn binding_token_evidence(
    status: u16,
    body: &BindingResponse,
    access: Option<&SecretValue>,
) -> bool {
    use crate::access_publication::{binding_bytes_are_graphic, binding_type_is_bearer};
    crate::access_renewal::binding_evidence(
        status,
        access.map(|value| {
            let bytes = value.expose().as_bytes();
            (bytes.is_empty(), binding_bytes_are_graphic(bytes))
        }),
        body.token_type
            .as_deref()
            .map(|kind| binding_type_is_bearer(kind.as_bytes())),
        body.issued_token_type.as_deref(),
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
// formal: blocked — Decode the optional header before checking its bytes and deciding whether to read the body. | reqwest::header::HeaderMap | Decided by renewal_checks::multipart_prefix and access_renewal::exchange_step. | auth::refresh::exchange::handle_tests::renewal_rejects_multipart_or_unreadable_headers_even_with_a_valid_token
pub(in crate::auth) fn multipart(headers: &reqwest::header::HeaderMap) -> bool {
    let multipart = headers.get(reqwest::header::CONTENT_TYPE).map(|value| {
        value
            .to_str()
            .ok()
            .map(|text| crate::renewal_checks::multipart_prefix(text.as_bytes()))
    });
    exchange_step(ExchangePoint::ContentType { multipart }) == ExchangeStep::Invalid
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
