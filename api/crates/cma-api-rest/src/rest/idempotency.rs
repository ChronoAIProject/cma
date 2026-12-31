//! Idempotent execution for REST commands that opt in.

use std::{sync::Arc, time::Duration};

use axum::{
    body::{to_bytes, Body, Bytes},
    extract::{FromRequest, FromRequestParts, Request},
    http::{header, request::Parts, HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use layer2_core::{Caller, OperationClaim, OperationStore, StoreError};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::idempotency_guard::{
    acquired_claim, capture_creation_digest, completion_target, covered_key_request, decoded_body,
    fresh_guard, json_media_type, legacy_guard, IdempotencyGuard,
};
pub use crate::IdempotencyProblem;

use super::{BodyProblem, RequestFailure};

const IDEMPOTENCY_KEY: &str = "idempotency-key";
#[cfg(test)]
const MAX_KEY_BYTES: usize = 255;
pub(super) const RETENTION: Duration = Duration::from_secs(24 * 60 * 60);
const EXECUTION_LEASE: Duration = Duration::from_secs(2 * 60);

/// Encode resource boundaries without letting opaque IDs alter the operation namespace.
pub(super) fn operation_scope(operation: &str, resources: &[&str]) -> String {
    serde_json::to_string(&(operation, resources)).expect("operation scopes contain only strings")
}

/// A JSON decoding result accompanied by the digest of the bytes that carried it.
pub(super) struct RequestBody<T> {
    value: Result<T, BodyProblem>,
    fingerprint: [u8; 32],
    creation_digest: Option<String>,
}

impl<T> RequestBody<T> {
    // formal: no decision — Return the decoder outcome and original fingerprint.
    pub(super) fn into_parts(self) -> (Result<T, BodyProblem>, [u8; 32]) {
        (self.value, self.fingerprint)
    }

    // formal: core — Borrow the exact successful decoded value. | idempotency_guard::decoded_body
    pub(super) fn value(&self) -> Option<&T> {
        decoded_body(&self.value)
    }

    // formal: no decision — Borrow the captured optional creation evidence.
    pub(super) fn creation_digest(&self) -> Option<&str> {
        self.creation_digest.as_deref()
    }
}

impl<T, S> FromRequest<S> for RequestBody<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = BodyProblem;

    // formal: core — Read or refuse the body using the original media and key observations. | request_rules::read_idempotent_body
    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let capture_creation = capture_creation_digest(
            request.uri().path(),
            request
                .extensions()
                .get::<Arc<dyn super::creation_outcomes::Backend>>()
                .is_some(),
        );
        let is_json = is_json_content_type(request.headers());
        // Unkeyed requests retain Axum's content-type-first rejection. A keyed
        // refusal still needs the raw bytes so its fingerprint can be replayed.
        if !crate::read_idempotent_body(is_json, request.headers().contains_key(IDEMPOTENCY_KEY)) {
            return Err(BodyProblem::missing_json_content_type());
        }
        let bytes = Bytes::from_request(request, state).await.map_err(|error| {
            BodyProblem::from(axum::extract::rejection::JsonRejection::from(error))
        })?;
        let value = if is_json {
            Json::<T>::from_bytes(&bytes)
                .map(|Json(value)| value)
                .map_err(BodyProblem::from)
        } else {
            Err(BodyProblem::missing_json_content_type())
        };
        Ok(Self {
            creation_digest: capture_creation
                .then(|| super::creation_outcomes::wire_digest(&bytes)),
            value,
            fingerprint: Sha256::digest(&bytes).into(),
        })
    }
}

// formal: core — Apply the exact JSON decision to the media parser's canonical names. | idempotency_guard::json_media_type
fn is_json_content_type(headers: &HeaderMap) -> bool {
    let Some(content_type) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<mime::Mime>().ok())
    else {
        return false;
    };
    // mime 0.3.17 normalizes the type names during parsing in src/parse.rs.
    json_media_type(
        content_type.type_().as_str(),
        content_type.subtype().as_str(),
        content_type.suffix().map(|name| name.as_str()),
    )
}

/// A validated optional operation key.
pub struct IdempotencyKey(Option<String>);

impl IdempotencyKey {
    // formal: no decision — Borrow the exact optional key stored by the extractor.
    pub fn value(&self) -> Option<&str> {
        self.0.as_deref()
    }
    /// Durable domain ledgers own their receipts and retain keys permanently.
    // formal: core — Return the exact required key or the missing-key refusal. | request_rules::require_idempotency_key
    pub fn into_required_value(self) -> Result<String, IdempotencyProblem> {
        crate::require_idempotency_key(self.0)
    }

    // formal: core — Keep the exact owned wrapper after checking that its key is present. | request_rules::require_idempotency_key
    pub(super) fn required(self) -> Result<Self, IdempotencyProblem> {
        crate::require_idempotency_key(self.0.as_ref())?;
        Ok(self)
    }

    /// Stable evidence for a confirmation record without retaining the HTTP
    /// operation key itself.
    pub(super) fn confirmation_hash(&self, domain: &str) -> Option<String> {
        self.0.as_ref().map(|key| {
            let mut digest = Sha256::new();
            digest.update(domain.as_bytes());
            digest.update([0]);
            digest.update(key.as_bytes());
            let digest = digest.finalize();
            digest.iter().map(|byte| format!("{byte:02x}")).collect()
        })
    }
}

impl<S> FromRequestParts<S> for IdempotencyKey
where
    S: Send + Sync,
{
    type Rejection = IdempotencyProblem;

    // formal: core — Select the exact first idempotency header and reject a repeat before validating the key. | request_rules::idempotency_header
    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let mut values = parts.headers.get_all(IDEMPOTENCY_KEY).iter();
        let first = values.next().map(HeaderValue::as_bytes);
        let Some(bytes) = crate::idempotency_header(first, values.next().is_some())? else {
            return Ok(Self(None));
        };
        if !layer2_core::operation::valid_idempotency_key(bytes) {
            return Err(IdempotencyProblem::Invalid);
        }
        let key = std::str::from_utf8(bytes)
            .map_err(|_| IdempotencyProblem::Invalid)?
            .to_owned();
        if !covered_key_request(
            super::creation_outcomes::is_covered_key(&key),
            parts.method.as_str(),
            parts.uri.path(),
            parts.uri.query().is_some(),
            parts
                .extensions
                .get::<Arc<dyn super::creation_outcomes::Backend>>()
                .is_some(),
        ) {
            return Err(IdempotencyProblem::Invalid);
        }
        Ok(Self(Some(key)))
    }
}

/// The REST store, durable claim and retained response of one operation.
pub(super) type Idempotency = IdempotencyGuard<Arc<dyn OperationStore>, OperationClaim, Response>;

impl IdempotencyGuard<Arc<dyn OperationStore>, OperationClaim, Response> {
    /// Reserve a key, identify a duplicate, or leave an unkeyed request alone.
    // formal: core — Return the exact retained guard or the legacy fenced refusal. | idempotency_guard::legacy_guard
    pub(super) async fn begin(
        key: IdempotencyKey,
        store: Arc<dyn OperationStore>,
        caller: &Caller,
        operation: impl Into<String>,
        fingerprint: [u8; 32],
    ) -> Result<Self, Response> {
        let guard = Self::begin_recoverable(key, store, caller, operation, fingerprint).await?;
        legacy_guard(guard).map_err(IntoResponse::into_response)
    }

    /// Inspect the existing outer receipt before consulting an additive ledger.
    /// Pending/recovery never grants permission to run the command again.
    // formal: core — Reserve the original claim for a keyed request and follow the proved store outcome. | reservation::stored_reservation_action
    pub(super) async fn begin_recoverable(
        key: IdempotencyKey,
        store: Arc<dyn OperationStore>,
        caller: &Caller,
        operation: impl Into<String>,
        fingerprint: [u8; 32],
    ) -> Result<Self, Response> {
        let Some(key) = key.0 else {
            return Ok(Self::Unkeyed);
        };
        let now = std::time::SystemTime::now();
        let claim = OperationClaim::new(
            caller.subject.clone(),
            operation,
            key,
            fingerprint,
            now + EXECUTION_LEASE,
            RETENTION,
        );
        let (reservation, replaced_expired) = store
            .reserve_detailed(&claim)
            .await
            .map_err(|error| RequestFailure::from(error).into_response())?;
        use crate::reservation::{stored_reservation_action, ReservationAction};

        Ok(match stored_reservation_action(reservation) {
            ReservationAction::Execute => Self::Acquired {
                store,
                claim,
                replaced_expired,
            },
            ReservationAction::Fenced(problem) => Self::Fenced(problem),
            ReservationAction::Refuse(problem) => return Err(problem.into_response()),
            ReservationAction::Replay(outcome) => Self::Replay(
                decode_response(&outcome)
                    .map_err(|error| RequestFailure::from(error).into_response())?,
            ),
        })
    }

    // formal: core — Borrow only the original claim of the acquired guard. | idempotency_guard::acquired_claim
    pub(super) fn claim(&self) -> Option<&OperationClaim> {
        acquired_claim(self)
    }

    /// Consume an acquired guard whose durable completion was already sealed
    /// atomically inside the domain command reservation transaction.
    // formal: no decision — Consume the guard already completed by the domain.
    pub(super) fn mark_completed(self) {
        let _ = self;
    }

    /// Record a pre-encoded outcome for an acquired operation and return the
    /// matching response to the caller.
    // formal: core — Complete only the exact acquired store and claim. | idempotency_guard::completion_target
    pub(super) async fn finish_encoded(self, response: Response, outcome: Vec<u8>) -> Response {
        let Some((store, claim)) = completion_target(self) else {
            return response;
        };
        if let Err(error) = store.complete(&claim, outcome).await {
            return RequestFailure::from(error).into_response();
        }
        response
    }

    /// Record the result of an acquired operation and return it to the caller.
    // formal: core — Encode only when this guard holds the original acquired claim. | idempotency_guard::acquired_claim
    pub(super) async fn finish<E>(self, result: Result<Response, E>) -> Response
    where
        E: IntoResponse,
    {
        let response = result.unwrap_or_else(IntoResponse::into_response);
        if acquired_claim(&self).is_none() {
            return response;
        }
        let (response, outcome) = match encode_response(response).await {
            Ok(recorded) => recorded,
            Err(error) => return RequestFailure::from(error).into_response(),
        };
        self.finish_encoded(response, outcome).await
    }
}

/// Begin one required, body-fingerprinted command and derive confirmation
/// evidence from its operation key without retaining the key itself.
// formal: core — Require the key before body processing and stop on the original replay or refusal. | idempotency_guard::fresh_guard
pub(super) async fn required_command<T: DeserializeOwned>(
    key: IdempotencyKey,
    store: Arc<dyn OperationStore>,
    caller: &Caller,
    operation: String,
    body: Result<RequestBody<T>, BodyProblem>,
) -> Result<(Idempotency, Result<T, BodyProblem>, String), Response> {
    let key = key.required().map_err(IntoResponse::into_response)?;
    let confirmation_hash = key
        .confirmation_hash(&operation)
        .expect("a required operation key has a digest");
    let (body, fingerprint) = match body {
        Ok(body) => body.into_parts(),
        Err(error) => return Err(RequestFailure::from(error).into_response()),
    };
    let guard = fresh_guard(Idempotency::begin(key, store, caller, operation, fingerprint).await)?;
    Ok((guard, body, confirmation_hash))
}

/// Begin a required command whose route deliberately has no request body.
// formal: core — Reserve the empty request with the same replay and refusal routing. | idempotency_guard::fresh_guard
pub(super) async fn required_empty_command(
    key: IdempotencyKey,
    store: Arc<dyn OperationStore>,
    caller: &Caller,
    operation: String,
) -> Result<Idempotency, Response> {
    let key = key.required().map_err(IntoResponse::into_response)?;
    let fingerprint = Sha256::digest([]).into();
    fresh_guard(Idempotency::begin(key, store, caller, operation, fingerprint).await)
}

#[derive(Serialize, Deserialize)]
struct RecordedResponse {
    status: u16,
    headers: Vec<(String, Vec<u8>)>,
    body: Vec<u8>,
}

pub(super) async fn encode_response(response: Response) -> Result<(Response, Vec<u8>), StoreError> {
    let (parts, body) = response.into_parts();
    let body = to_bytes(body, usize::MAX)
        .await
        .map_err(|error| StoreError::Malformed(format!("operation outcome body: {error}")))?;
    let recorded = RecordedResponse {
        status: parts.status.as_u16(),
        headers: parts
            .headers
            .iter()
            .map(|(name, value)| (name.as_str().to_owned(), value.as_bytes().to_vec()))
            .collect(),
        body: body.to_vec(),
    };
    let outcome = serde_json::to_vec(&recorded)
        .map_err(|error| StoreError::Malformed(format!("operation outcome encoding: {error}")))?;
    Ok((Response::from_parts(parts, Body::from(body)), outcome))
}

pub(super) fn decode_response(outcome: &[u8]) -> Result<Response, StoreError> {
    let recorded: RecordedResponse = serde_json::from_slice(outcome)
        .map_err(|error| StoreError::Malformed(format!("stored operation outcome: {error}")))?;
    let status = StatusCode::from_u16(recorded.status)
        .map_err(|error| StoreError::Malformed(format!("stored operation status: {error}")))?;
    let mut response = Response::builder().status(status);
    for (name, value) in recorded.headers {
        let name = HeaderName::from_bytes(name.as_bytes())
            .map_err(|error| StoreError::Malformed(format!("stored operation header: {error}")))?;
        let value = HeaderValue::from_bytes(&value).map_err(|error| {
            StoreError::Malformed(format!("stored operation header value: {error}"))
        })?;
        response = response.header(name, value);
    }
    response
        .body(Body::from(recorded.body))
        .map_err(|error| StoreError::Malformed(format!("stored operation response: {error}")))
}

#[cfg(test)]
mod tests;
