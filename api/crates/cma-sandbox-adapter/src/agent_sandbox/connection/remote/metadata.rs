//! Refresh Workload Identity access tokens for the pinned remote API only.
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use http::{header, HeaderValue, Request, Uri};
use kube::client::Body;
use serde::Deserialize;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tower::{buffer::Buffer, BoxError, Layer, Service, ServiceExt};

use super::token_policy::{
    metadata_chunk_fits, metadata_refresh_delay, metadata_reply_allowed, metadata_target_allowed,
    metadata_token_allowed, metadata_token_is_fresh,
};
use super::{unavailable, Result, WireValueError};

const ENDPOINT: &str =
    "http://metadata.google.internal/computeMetadata/v1/instance/service-accounts/default/token";

mod transport;

#[cfg(test)]
use super::token_policy::RESPONSE_LIMIT;

// formal: blocked — Build the metadata layer for the configured cluster and fixed token endpoint. | kube and HTTP | Bind the supplied cluster URL to the fixed token endpoint and timeout. | agent_sandbox::connection::remote::metadata::tests::metadata_client_builds_with_the_configured_cluster
pub(super) fn client(config: kube::Config) -> Result<kube::Client> {
    let layer = MetadataLayer {
        target: config.cluster_url.clone(),
        tokens: Arc::new(MetadataTokens::new(ENDPOINT, Duration::from_secs(5))?),
    };
    transport::client(config, &layer)
}

struct CachedToken {
    authorization: HeaderValue,
    refresh_at: Instant,
}
struct MetadataTokens {
    endpoint: String,
    client: reqwest::Client,
    cache: Mutex<Option<CachedToken>>,
    timeout: Duration,
}
#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u64,
    token_type: String,
}
impl MetadataTokens {
    // formal: no decision — Build an empty cache and configure reqwest with the supplied endpoint and timeout, disabling proxies and redirects.
    fn new(endpoint: &str, timeout: Duration) -> Result<Self> {
        Ok(Self {
            endpoint: endpoint.into(),
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(timeout)
                .connect_timeout(timeout)
                .build()
                .map_err(|_| token_unavailable())?,
            cache: Mutex::new(None),
            timeout,
        })
    }
    // formal: blocked — Apply the same request timeout to locking and returning the credential. | Tokio clock and lock | Await the original cached authorization and report the fixed unavailable result on timeout. | agent_sandbox::connection::remote::metadata::tests::metadata_request_timeout_is_bounded_and_redirects_are_never_followed
    async fn authorization(&self) -> Result<HeaderValue> {
        tokio::time::timeout(self.timeout, self.cached_authorization())
            .await
            .map_err(|_| token_unavailable())?
    }
    // formal: core — Refresh behind the cache lock and retain only a verified token within its checked lease. | HTTP, Tokio clock and cache lock | agent_sandbox::connection::remote::metadata::tests::one_long_lived_kubernetes_client_refreshes_metadata_token_before_expiry | agent_sandbox::connection::remote::token_policy::metadata_token_is_fresh
    async fn cached_authorization(&self) -> Result<HeaderValue> {
        let mut cache = self.cache.lock().await;
        let started = Instant::now();
        if let Some(cached) = cache
            .as_ref()
            .filter(|cached| metadata_token_is_fresh(started.cmp(&cached.refresh_at)))
        {
            return Ok(cached.authorization.clone());
        }
        // A failed refresh never reuses a stale token or another credential source.
        *cache = None;
        let mut response = self
            .client
            .get(&self.endpoint)
            .header("Metadata-Flavor", "Google")
            .send()
            .await
            .map_err(|_| token_unavailable())?;
        if !metadata_reply_allowed(
            response.status().as_u16(),
            response
                .headers()
                .get("Metadata-Flavor")
                .and_then(|value| value.to_str().ok()),
            response.content_length(),
        ) {
            return Err(token_unavailable());
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| token_unavailable())? {
            if !metadata_chunk_fits(bytes.len(), chunk.len()) {
                return Err(token_unavailable());
            }
            bytes.extend_from_slice(&chunk);
        }
        let token: TokenResponse =
            serde_json::from_slice(&bytes).map_err(|_| token_unavailable())?;
        if !metadata_token_allowed(
            &token.token_type,
            token.expires_in,
            token.access_token.as_bytes(),
        ) {
            return Err(token_unavailable());
        }
        let mut authorization = HeaderValue::from_str(&format!("Bearer {}", token.access_token))
            .map_err(|_| token_unavailable())?;
        authorization.set_sensitive(true);
        let refresh_delay =
            metadata_refresh_delay(token.expires_in).ok_or_else(token_unavailable)?;
        let refresh_at = started + Duration::from_secs(refresh_delay);
        if !metadata_token_is_fresh(Instant::now().cmp(&refresh_at)) {
            return Err(token_unavailable());
        }
        *cache = Some(CachedToken {
            authorization: authorization.clone(),
            refresh_at,
        });
        Ok(authorization)
    }
}
// formal: no decision — Render the metadata failure without response content.
fn token_unavailable() -> WireValueError {
    unavailable("Google metadata access token is unavailable")
}

#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct MetadataPreDispatchError(WireValueError);

#[derive(Clone)]
struct MetadataLayer {
    target: Uri,
    tokens: Arc<MetadataTokens>,
}
impl<S> Layer<S> for MetadataLayer
where
    S: Service<Request<Body>> + Send + 'static,
    S::Future: Send + 'static,
    S::Error: Into<BoxError> + Send + Sync,
    S::Response: Send + 'static,
{
    type Service = MetadataService<Buffer<Request<Body>, S::Future>>;
    // formal: no decision — Wrap the existing service with its pinned URI and shared cache.
    fn layer(&self, inner: S) -> Self::Service {
        MetadataService {
            inner: Buffer::new(inner, 64),
            target: self.target.clone(),
            tokens: self.tokens.clone(),
        }
    }
}
#[derive(Clone)]
struct MetadataService<S> {
    inner: S,
    target: Uri,
    tokens: Arc<MetadataTokens>,
}
impl<S> Service<Request<Body>> for MetadataService<S>
where
    S: Service<Request<Body>> + Clone + Send + 'static,
    S::Future: Send + 'static,
    S::Error: Into<BoxError>,
    S::Response: Send + 'static,
{
    type Response = S::Response;
    type Error = BoxError;
    type Future =
        Pin<Box<dyn Future<Output = std::result::Result<Self::Response, BoxError>> + Send>>;
    // formal: no decision — Report readiness of the bounded service wrapper.
    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<std::result::Result<(), BoxError>> {
        Poll::Ready(Ok(()))
    }
    // formal: core — Bind credential acquisition and send to the checked request target. | HTTP service and async token cache | agent_sandbox::connection::remote::metadata::tests::foreign_request_uri_or_host_is_refused_before_token_fetch_or_cluster_io | agent_sandbox::connection::remote::token_policy::metadata_target_allowed
    fn call(&mut self, mut request: Request<Body>) -> Self::Future {
        let inner = self.inner.clone();
        let tokens = self.tokens.clone();
        let target = self.target.clone();
        Box::pin(async move {
            if !metadata_target_allowed(
                request
                    .uri()
                    .authority()
                    .map(|authority| authority.as_str().as_bytes()),
                request.uri().scheme_str().map(str::as_bytes),
                request
                    .headers()
                    .get(header::HOST)
                    .map(HeaderValue::as_bytes),
                target
                    .authority()
                    .map(|authority| authority.as_str().as_bytes()),
                target.scheme_str().map(str::as_bytes),
            ) {
                return Err(MetadataPreDispatchError(unavailable(
                    "native Kubernetes request target changed",
                ))
                .into());
            }
            let authorization = tokens
                .authorization()
                .await
                .map_err(MetadataPreDispatchError)?;
            request
                .headers_mut()
                .insert(header::AUTHORIZATION, authorization);
            inner.oneshot(request).await.map_err(Into::into)
        })
    }
}

#[cfg(test)]
mod tests;
