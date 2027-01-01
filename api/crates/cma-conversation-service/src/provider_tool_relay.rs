//! Fixed canonical MCP transport with server-held issuer custody.
use crate::handoff_recovery::recovery_response;
#[cfg(test)]
use crate::provider_tool_policy::RESPONSE_BYTES;
use crate::provider_tool_policy::{
    provider_response_headers_reflect, provider_tool_body, provider_tool_capability,
    provider_tool_credential_bytes,
    provider_decoded_fields_reflect, provider_tool_json_media, provider_tool_response_chunk,
    provider_tool_response_head, provider_tool_response_json, provider_tool_setup,
    provider_tool_single_header, provider_tool_target, ProviderToolBodyRefusal,
};
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Router,
};
use std::{sync::Arc, time::Duration};

const REQUEST_BYTES: usize = 128 * 1024;
const DEADLINE: Duration = Duration::from_secs(70);

/// Supplies the configured upstream and the current owned issuer credential.
#[async_trait::async_trait]
pub trait AuthoritySource: Send + Sync {
    type Credential: AsRef<str> + Send;

    async fn current(
        &self,
        capability: &str,
        setup: bool,
    ) -> Result<(url::Url, Self::Credential), Response>;
}

struct RelayState<S> {
    source: S,
    client: reqwest::Client,
}

/// Serve provider-tool requests using the application's current authority.
// formal: no decision — Configure the fixed HTTP client and mount the relay handler.
pub fn router<S: AuthoritySource + 'static>(source: S) -> Router {
    let client = cma_kit_http::outgoing::no_redirect_client()
        .connect_timeout(Duration::from_secs(2))
        .timeout(DEADLINE)
        .no_proxy()
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .build()
        .expect("relay client builds");
    Router::new()
        .route("/api/v1/provider-tools", post(invoke::<S>))
        .with_state(Arc::new(RelayState { source, client }))
}

// formal: core — Return the exact completed reply or the timeout refusal, including the cache guard. | handoff_recovery::recovery_response
async fn invoke<S: AuthoritySource>(
    State(state): State<Arc<RelayState<S>>>,
    request: Request,
) -> Response {
    let completed = tokio::time::timeout(DEADLINE, accept(state, request)).await;
    let mut response = match recovery_response(completed) {
        Some(response) => response,
        None => refused(),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

// formal: core — Apply the target, header, bounded body and setup results before requesting current authority. | provider_tool_policy::provider_tool_body
async fn accept<S: AuthoritySource>(state: Arc<RelayState<S>>, request: Request) -> Response {
    if !provider_tool_target(
        request.uri().query().is_some(),
        request.uri().scheme().is_some(),
        request.uri().authority().is_some(),
        request.headers().contains_key(header::CONTENT_ENCODING),
    ) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let mut authorizations = request.headers().get_all(header::AUTHORIZATION).iter();
    let capability = authorizations
        .next()
        .and_then(|v| v.to_str().ok())
        .and_then(provider_tool_capability);
    let Some(capability) = capability else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Ok(Some(capability)) =
        provider_tool_single_header(Some(capability.to_owned()), authorizations.next())
    else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let mut content_types = request.headers().get_all(header::CONTENT_TYPE).iter();
    let first = content_types.next();
    let media_type_allowed = first
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| provider_tool_json_media(v.trim().as_bytes()));
    if !media_type_allowed {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    if provider_tool_single_header(first, content_types.next()).is_err() {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let (parts, body) = request.into_parts();
    let read = tokio::time::timeout(Duration::from_secs(5), to_bytes(body, REQUEST_BYTES)).await;
    let body = match provider_tool_body(read) {
        Ok(body) => body,
        Err(ProviderToolBodyRefusal::TooLarge) => {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response()
        }
        Err(ProviderToolBodyRefusal::TimedOut) => {
            return StatusCode::REQUEST_TIMEOUT.into_response()
        }
    };
    let Some(setup) = setup_request(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (upstream, credential) = match state.source.current(&capability, setup).await {
        Ok(authority) => authority,
        Err(response) => return response,
    };
    forward(
        &state.client,
        upstream,
        credential.as_ref(),
        &parts.headers,
        body.to_vec(),
    )
    .await
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Rpc {
    jsonrpc: String,
    method: String,
    #[serde(default)]
    id: Option<serde_json::Value>,
    #[serde(default)]
    params: serde_json::Value,
}

// formal: core — Decode the RPC envelope and apply the exact revision and method rule. | provider_tool_policy::provider_tool_setup
fn setup_request(body: &[u8]) -> Option<bool> {
    let rpc: Rpc = recovery_response(serde_json::from_slice(body))?;
    let _ = (rpc.id, rpc.params);
    provider_tool_setup(&rpc.jsonrpc, &rpc.method)
}

// formal: core — Send once and apply the checked header, bounded chunk and credential rules before returning bytes. | provider_tool_policy::provider_tool_credential_bytes
async fn forward(
    client: &reqwest::Client,
    upstream: url::Url,
    credential: &str,
    headers: &HeaderMap,
    body: Vec<u8>,
) -> Response {
    let mut outbound = reqwest::Request::new(reqwest::Method::POST, upstream);
    for name in ["content-type", "accept", "mcp-protocol-version"] {
        let mut values = headers.get_all(name).iter();
        let Ok(value) = provider_tool_single_header(values.next(), values.next()) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        if let Some(value) = value {
            outbound
                .headers_mut()
                .insert(axum::http::HeaderName::from_static(name), value.clone());
        }
    }
    let Some(mut bearer) =
        recovery_response(HeaderValue::from_str(&format!("Bearer {credential}")))
    else {
        return refused();
    };
    bearer.set_sensitive(true);
    outbound.headers_mut().insert(header::AUTHORIZATION, bearer);
    outbound.headers_mut().insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    *outbound.body_mut() = Some(body.into());
    // No retry: tools may have effects even when the remote response is lost.
    let Some(mut remote) = recovery_response(client.execute(outbound).await) else {
        return refused();
    };
    if !provider_tool_response_head(
        remote.status().as_u16(),
        remote
            .headers()
            .get(header::CONTENT_ENCODING)
            .map(HeaderValue::as_bytes),
    ) {
        return refused();
    }
    {
        let response_headers: Vec<_> = remote
            .headers()
            .iter()
            .map(|(name, value)| (name.as_str().as_bytes(), value.as_bytes()))
            .collect();
        if provider_response_headers_reflect(&response_headers, credential.as_bytes()) {
            return refused();
        }
    }
    let mut bytes = Vec::new();
    loop {
        match recovery_response(remote.chunk().await) {
            Some(Some(chunk)) if provider_tool_response_chunk(bytes.len(), chunk.len()) => {
                bytes.extend_from_slice(&chunk)
            }
            Some(None) => break,
            _ => return refused(),
        }
    }
    if provider_tool_credential_bytes(&bytes, credential.as_bytes()) {
        return refused();
    }
    if let Some(body) = provider_tool_response_json(&bytes) {
        let Some(json) = recovery_response(serde_json::from_slice::<serde_json::Value>(body))
        else {
            return refused();
        };
        if reflects(&json, credential.as_bytes()) {
            return refused();
        }
    }
    let mut response = Response::new(Body::from(bytes));
    *response.status_mut() = remote.status();
    for name in ["content-type", "mcp-protocol-version", "retry-after"] {
        if let Some(value) = remote.headers().get(name) {
            response
                .headers_mut()
                .insert(axum::http::HeaderName::from_static(name), value.clone());
        }
    }
    response
}

// formal: core — Apply the full-sequence credential rule to every decoded string and object key. | provider_tool_policy::provider_decoded_fields_reflect
fn reflects(value: &serde_json::Value, credential: &[u8]) -> bool {
    let mut fields = Vec::new();
    collect_decoded_text(value, &mut fields);
    provider_decoded_fields_reflect(&fields, credential)
}

// formal: no decision — Borrow every original string and object key in the JSON library's traversal order.
fn collect_decoded_text<'a>(value: &'a serde_json::Value, fields: &mut Vec<&'a [u8]>) {
    match value {
        serde_json::Value::String(value) => fields.push(value.as_bytes()),
        serde_json::Value::Array(values) => {
            for value in values {
                collect_decoded_text(value, fields);
            }
        }
        serde_json::Value::Object(values) => {
            for (key, value) in values {
                fields.push(key.as_bytes());
                collect_decoded_text(value, fields);
            }
        }
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

// formal: no decision — Build the fixed unconfirmed-response status and body.
fn refused() -> Response {
    (StatusCode::BAD_GATEWAY, "tool response is unconfirmed").into_response()
}

#[cfg(test)]
mod tests;
