//! Fixed canonical MCP transport with server-held issuer custody.
use crate::{auth::persistence::SecretValue, store::MongoProviderToolSource};
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Router,
};
#[cfg(test)]
use cma_conversation_service::provider_tool_policy::RESPONSE_BYTES;
use cma_conversation_service::provider_tool_policy::{
    provider_tool_body, provider_tool_capability, provider_tool_credential_bytes,
    provider_tool_json_media, provider_tool_response_chunk, provider_tool_response_head,
    provider_tool_setup, provider_tool_single_header, provider_tool_target,
    ProviderToolBodyRefusal,
};
use std::{sync::Arc, time::Duration};

const REQUEST_BYTES: usize = 128 * 1024;
const DEADLINE: Duration = Duration::from_secs(70);

#[async_trait::async_trait]
trait Authenticate: Send + Sync {
    async fn current(
        &self,
        capability: &str,
        setup: bool,
    ) -> layer3_adapter::Result<(url::Url, SecretValue)>;
}

#[async_trait::async_trait]
impl Authenticate for MongoProviderToolSource {
    async fn current(
        &self,
        capability: &str,
        setup: bool,
    ) -> layer3_adapter::Result<(url::Url, SecretValue)> {
        let authority = self.authenticate_relay(capability, setup).await?;
        Ok((authority.upstream, authority.credential))
    }
}

#[derive(Clone)]
struct RelayState {
    source: Arc<dyn Authenticate>,
    client: reqwest::Client,
}

pub(crate) fn router(source: Arc<MongoProviderToolSource>) -> Router {
    routes(source)
}

fn routes(source: Arc<dyn Authenticate>) -> Router {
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
        .route("/api/v1/provider-tools", post(invoke))
        .with_state(RelayState { source, client })
}

async fn invoke(State(state): State<RelayState>, request: Request) -> Response {
    let mut response = match tokio::time::timeout(DEADLINE, accept(state, request)).await {
        Ok(response) => response,
        Err(_) => refused(),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

async fn accept(state: RelayState, request: Request) -> Response {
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
        Err(layer3_adapter::AdapterError::AccessRevoked) => {
            return layer1_public::rest::account_deletion_problem(
                layer2_core::account_deletion::AccountDeletionError::InProgress,
            )
        }
        Err(
            layer3_adapter::AdapterError::Unavailable(_)
            | layer3_adapter::AdapterError::RuntimeStartupHold(_)
            | layer3_adapter::AdapterError::TransactionCleanupCapacityExhausted,
        ) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Err(_) => return StatusCode::UNAUTHORIZED.into_response(),
    };
    forward(
        &state.client,
        upstream,
        credential,
        &parts.headers,
        body.to_vec(),
    )
    .await
}

fn setup_request(body: &[u8]) -> Option<bool> {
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
    let rpc: Rpc = serde_json::from_slice(body).ok()?;
    let _ = (rpc.id, rpc.params);
    provider_tool_setup(&rpc.jsonrpc, &rpc.method)
}

async fn forward(
    client: &reqwest::Client,
    upstream: url::Url,
    credential: SecretValue,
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
    let Ok(mut bearer) = HeaderValue::from_str(&format!("Bearer {}", credential.expose())) else {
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
    let Ok(mut remote) = client.execute(outbound).await else {
        return refused();
    };
    if !provider_tool_response_head(
        remote.status().as_u16(),
        remote
            .headers()
            .get(header::CONTENT_ENCODING)
            .map(HeaderValue::as_bytes),
    ) || remote.headers().iter().any(|(name, value)| {
        provider_tool_credential_bytes(name.as_str().as_bytes(), credential.expose().as_bytes())
            || provider_tool_credential_bytes(value.as_bytes(), credential.expose().as_bytes())
    }) {
        return refused();
    }
    let mut bytes = Vec::new();
    loop {
        match remote.chunk().await {
            Ok(Some(chunk)) if provider_tool_response_chunk(bytes.len(), chunk.len()) => {
                bytes.extend_from_slice(&chunk)
            }
            Ok(None) => break,
            _ => return refused(),
        }
    }
    if provider_tool_credential_bytes(&bytes, credential.expose().as_bytes()) {
        return refused();
    }
    if !bytes.is_empty() {
        let Ok(json) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            return refused();
        };
        if reflects(&json, credential.expose()) {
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

fn reflects(value: &serde_json::Value, secret: &str) -> bool {
    match value {
        serde_json::Value::String(value) => value.contains(secret),
        serde_json::Value::Array(values) => values.iter().any(|value| reflects(value, secret)),
        serde_json::Value::Object(values) => values
            .iter()
            .any(|(key, value)| key.contains(secret) || reflects(value, secret)),
        _ => false,
    }
}
fn refused() -> Response {
    (StatusCode::BAD_GATEWAY, "tool response is unconfirmed").into_response()
}

#[cfg(test)]
mod tests;
