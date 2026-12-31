//! Forward one request and stream the owner reply under the original capacity permit and deadline.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("forward_spec.rs");

// Rule — Strip private handoff receipts and projected identity before signing the forwarded request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures request_field_rule(name, result)))]
pub fn request_field(name: &str) -> bool {
    name != "x-cma-file-owner-handoff"
        && name != "x-cma-file-write-not-entered"
        && name != "x-cma-file-preview-identity"
}

// Rule — Hide hop-specific transport fields and private owner receipts from the browser.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_field_rule(name, result)))]
pub fn response_field(name: &str) -> bool {
    name != "connection"
        && name != "transfer-encoding"
        && name != "keep-alive"
        && name != "upgrade"
        && name != "proxy-authenticate"
        && name != "proxy-authorization"
        && name != "trailer"
        && name != "x-cma-file-owner-handoff"
        && name != "x-cma-file-write-not-entered"
}

// Rule — Settings always require a receipt verifier. Conditional edits require the enabled peer feature.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures track_write_rule(settings, enabled, eligible, result)))]
pub fn track_write(settings: bool, enabled: bool, eligible: bool) -> bool {
    settings || (enabled && eligible)
}

// Rule — Only an HTTP 503 with a matching verified receipt proves that a write never entered.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures peer_refused_rule(status, verified, result)))]
pub fn peer_refused(status: u16, verified: bool) -> bool {
    status == 503 && verified
}

// Rule — Record the HTTP client and server error classes from the peer response.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures peer_error_rule(status, result)))]
pub fn peer_error(status: u16) -> bool {
    status >= 400 && status < 600
}

// Rule — A connection failure allows a new lookup. A peer response requires 503 and a single owner handoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_recovery_rule(connect_failure, status, reported, result)))]
pub fn read_recovery(connect_failure: bool, status: Option<u16>, reported: bool) -> bool {
    match status {
        Some(code) => code == 503 && reported,
        None => connect_failure,
    }
}

use crate::{file_read, file_write, ingress};
use std::time::Duration;

/// The host owns credentials, diagnostics and capacity. No private identity crosses the wire unsigned.
pub trait Peer {
    type Destination;
    type Claim;
    type Receipt: Send;
    type Diagnostic;
    type Trigger;
    type Permit: Send + 'static;

    fn forwarded(name: &str) -> bool;
    fn sign(
        &self,
        destination: &Self::Destination,
        request: &Request,
        headers: HeaderMap,
        body: &[u8],
    ) -> Result<HeaderMap, Failure>;
    fn sign_preview(
        &self,
        destination: &Self::Destination,
        request: &Request,
        headers: HeaderMap,
        claim: Self::Claim,
    ) -> Result<HeaderMap, Failure>;
    fn proof(headers: &HeaderMap) -> &[u8];
    fn correlate(diagnostic: &mut Self::Diagnostic, proof: &[u8]);
    fn settings(request: &Request) -> bool;
    fn enabled(&self) -> bool;
    fn verifier(&self, proof: &[u8]) -> Self::Receipt;
    fn verify(receipt: &Self::Receipt, headers: &HeaderMap) -> bool;
    fn address(destination: &Self::Destination) -> &str;
    fn client(&self) -> &reqwest::Client;
    fn connection_failed() -> Self::Trigger;
    fn owner_handoff() -> Self::Trigger;
    fn signature_refusal(diagnostic: Option<&Self::Diagnostic>) -> Response;
    fn transport_refusal(diagnostic: Option<&Self::Diagnostic>) -> Response;
    fn response_refusal(diagnostic: Option<&Self::Diagnostic>) -> Response;
    fn record(diagnostic: &Self::Diagnostic, status: StatusCode);
}

use axum::{
    body::Body,
    extract::Request,
    http::{HeaderMap, StatusCode},
    response::Response,
};
use futures_util::StreamExt as _;
use reqwest::RequestBuilder;
use tokio::time::Instant;

pub enum Failure {
    Signature,
    Connect,
    Transport,
    WriteNotEntered,
}

// formal: no decision — Read the monotonic clock and add the original one-minute peer budget.
pub fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(60)
}

// formal: core — Prepare the signed request before deferring its transport under the same deadline. | forward::track_write
pub fn send<P: Peer>(
    relay: &P,
    destination: P::Destination,
    request: &Request,
    body: &[u8],
    browser_claim: Option<P::Claim>,
    deadline: Instant,
    diagnostic: Option<&mut P::Diagnostic>,
) -> impl std::future::Future<Output = Result<reqwest::Response, Failure>> + use<P> {
    let outgoing = prepare::<P>(relay, destination, request, body, browser_claim, diagnostic);
    send_prepared::<P>(outgoing, deadline)
}

// formal: core — Use the original deadline and authenticate the write receipt before reporting non-entry. | forward::peer_refused
async fn send_prepared<P: Peer>(
    outgoing: Result<(RequestBuilder, Option<P::Receipt>), Failure>,
    deadline: Instant,
) -> Result<reqwest::Response, Failure> {
    let (request, write_tag) = outgoing?;
    match tokio::time::timeout_at(deadline, request.send()).await {
        Ok(Ok(response))
            if peer_refused(
                response.status().as_u16(),
                response.status() == StatusCode::SERVICE_UNAVAILABLE
                    && write_tag
                        .as_ref()
                        .is_some_and(|tag| P::verify(tag, response.headers())),
            ) =>
        {
            Err(Failure::WriteNotEntered)
        }
        Ok(Ok(response)) => Ok(response),
        Ok(Err(error)) if error.is_connect() => Err(Failure::Connect),
        _ => Err(Failure::Transport),
    }
}

// formal: core — Apply the private header filter before signing and retain a verifier only for admitted writes. | forward::track_write
fn prepare<P: Peer>(
    relay: &P,
    destination: P::Destination,
    request: &Request,
    body: &[u8],
    browser_claim: Option<P::Claim>,
    diagnostic: Option<&mut P::Diagnostic>,
) -> Result<(RequestBuilder, Option<P::Receipt>), Failure> {
    let mut headers = HeaderMap::new();
    for (name, value) in ingress::headers(request) {
        if request_field(name.as_str()) && P::forwarded(name.as_str()) {
            headers.append(name, value.clone());
        }
    }
    let headers = match browser_claim {
        Some(claim) => relay.sign_preview(&destination, request, headers, claim),
        None => relay.sign(&destination, request, headers, body),
    }?;
    if let Some(diagnostic) = diagnostic {
        P::correlate(diagnostic, P::proof(&headers));
    }
    let settings = P::settings(request);
    let enabled = !settings && relay.enabled();
    let write_tag = track_write(
        settings,
        enabled,
        enabled && file_write::eligible(request.uri().path(), request.method(), body),
    )
    .then(|| relay.verifier(P::proof(&headers)));
    let url = format!(
        "{}{}",
        P::address(&destination).trim_end_matches('/'),
        request
            .uri()
            .path_and_query()
            .map_or("/", |value| value.as_str())
    );
    Ok((
        relay
            .client()
            .request(request.method().clone(), url)
            .headers(headers)
            .body(body.to_vec()),
        write_tag,
    ))
}

// formal: core — Project transport results and the checked owner report into the retry policy. | forward::read_recovery
pub fn handoff<P: Peer>(outcome: &Result<reqwest::Response, Failure>) -> Option<P::Trigger> {
    match outcome {
        Err(Failure::Connect) if read_recovery(true, None, false) => Some(P::connection_failed()),
        Ok(response)
            if read_recovery(
                false,
                Some(response.status().as_u16()),
                response.status() == StatusCode::SERVICE_UNAVAILABLE
                    && file_read::reported(response.headers()),
            ) =>
        {
            Some(P::owner_handoff())
        }
        _ => None,
    }
}

// formal: core — Record error responses and stream the permitted body with the original deadline and filtered headers. | forward::response_field
pub fn finish<P: Peer>(
    outcome: Result<reqwest::Response, Failure>,
    permit: P::Permit,
    deadline: Instant,
    diagnostic: Option<&P::Diagnostic>,
) -> Response {
    let response = match outcome {
        Ok(response) => response,
        Err(Failure::Signature) => return P::signature_refusal(diagnostic),
        Err(Failure::Connect | Failure::Transport) => {
            return P::transport_refusal(diagnostic);
        }
        Err(Failure::WriteNotEntered) => {
            return P::response_refusal(diagnostic);
        }
    };
    let status = response.status();
    if let Some(diagnostic) = diagnostic.filter(|_| peer_error(status.as_u16())) {
        P::record(diagnostic, status);
    }
    let headers = response.headers().clone();
    // Keep the original relay deadline and capacity permit through the body.
    let stream = futures_util::stream::unfold(
        Some((response.bytes_stream(), permit)),
        move |state| async move {
            let (mut stream, permit) = state?;
            let next = tokio::time::timeout_at(deadline, stream.next()).await;
            let result = match next {
                Ok(Some(result)) => result.map_err(|_| std::io::Error::other("owner relay ended")),
                Ok(None) => return None,
                Err(_) => {
                    return Some((
                        Err(std::io::Error::new(
                            std::io::ErrorKind::TimedOut,
                            "owner relay deadline exceeded",
                        )),
                        None,
                    ))
                }
            };
            Some((result, Some((stream, permit))))
        },
    );
    let mut result = Response::new(Body::from_stream(stream));
    *result.status_mut() = status;
    for (name, value) in &headers {
        if response_field(name.as_str()) {
            result.headers_mut().append(name, value.clone());
        }
    }
    result
}

// formal: core — Supply the same deadline, permit and diagnostics through the two peer operations. | forward::response_field
pub async fn forward<P: Peer>(
    relay: &P,
    destination: P::Destination,
    request: Request,
    body: &[u8],
    permit: P::Permit,
    mut diagnostic: Option<P::Diagnostic>,
) -> Response {
    let deadline = deadline();
    let outcome = send(
        relay,
        destination,
        &request,
        body,
        None,
        deadline,
        diagnostic.as_mut(),
    )
    .await;
    finish::<P>(outcome, permit, deadline, diagnostic.as_ref())
}
