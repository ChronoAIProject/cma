//! S3 object transport through the existing authenticated storage service.
//! Source paths are content-addressed and writes require its durable generation
//! fence. Neither a storage URL nor a machine credential is returned to users.
/// Deployment-owned object storage settings supplied by the host.
#[derive(Clone)]
pub struct DocumentStorageConfig {
    pub resilience_enabled: bool,
    pub platform_origin: String,
    pub bucket: String,
    pub client_id: String,
    pub client_secret: zeroize::Zeroizing<String>,
}

use crate::document_artifacts::{
    digest, DocumentBlobStore, DocumentError, DocumentSourceWrite, MAX_DOCUMENT_BYTES,
};
use crate::rules::{
    storage_http_outcome, storage_transport, CredentialReplay, StorageHttpOutcome, StorageTransport,
};
use reqwest::{Client, Method, Response};
use serde::Deserialize;
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

mod legacy;
pub mod maintenance;
mod token;

#[cfg(test)]
pub(crate) mod test_support;
use token::StorageToken;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(12);
// Includes token-state/refresh waits, retries, jitter and response body reads.
const OPERATION_TIMEOUT: Duration = Duration::from_secs(30);
const GET_TRANSPORT_ATTEMPTS: usize = 2;

// formal: blocked — url::Url::parse provides the origin result and Url::set_path encodes the bucket endpoint.
fn storage_objects_url(config: &DocumentStorageConfig) -> Result<url::Url, String> {
    let mut objects = url::Url::parse(&config.platform_origin)
        .map_err(|_| "document storage origin is invalid")?;
    objects.set_path(&format!(
        "/api/v1/proxy/s/chrono-storage-service/api/buckets/{}/objects",
        config.bucket
    ));
    Ok(objects)
}

// formal: no decision — Hash the canonical object namespace.
pub fn namespace_sha256(config: &DocumentStorageConfig) -> Result<String, String> {
    Ok(digest(storage_objects_url(config)?.as_str().as_bytes()))
}

pub struct StorageDocuments {
    http: Client,
    config: DocumentStorageConfig,
    read_only: bool,
    token: StorageToken,
    legacy_token: legacy::SerializedToken,
}
impl StorageDocuments {
    // formal: no decision — Select writable configuration and delegate to with_access.
    pub fn new(config: DocumentStorageConfig) -> Result<Arc<Self>, String> {
        Self::with_access(config, false)
    }
    // formal: no decision — Construct the read-only object client.
    pub fn read_only(config: DocumentStorageConfig) -> Result<Arc<Self>, String> {
        Self::with_access(config, true)
    }
    // formal: blocked — reqwest::ClientBuilder::build and url::Url::parse supply construction outcomes. The resilience setting is applied to the opaque client builder.
    fn with_access(config: DocumentStorageConfig, read_only: bool) -> Result<Arc<Self>, String> {
        let builder = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .user_agent("cma-document-storage");
        let builder = if config.resilience_enabled {
            builder.retry(reqwest::retry::never())
        } else {
            builder
        };
        let http = builder
            .build()
            .map_err(|_| "document storage HTTP client could not be built")?;
        let origin = url::Url::parse(&config.platform_origin)
            .map_err(|_| "document storage origin is invalid")?;
        let token = StorageToken::new(
            http.clone(),
            origin,
            config.client_id.clone(),
            config.client_secret.clone(),
            crate::rules::storage_scope(read_only),
        );
        Ok(Arc::new(Self {
            http,
            config,
            read_only,
            token,
            legacy_token: Default::default(),
        }))
    }
    // formal: blocked — url::Url::path_segments_mut and query_pairs_mut build the download suffix and fenced upload query. document_path validates the actual key before construction.
    fn object_url(
        &self,
        key: &str,
        write: Option<(&str, u64, bool)>,
    ) -> Result<url::Url, DocumentError> {
        if !valid_key(key) {
            return Err(DocumentError::Invalid);
        }
        let mut url = storage_objects_url(&self.config).map_err(|_| DocumentError::Unavailable)?;
        use crate::rules::ObjectRoute;
        let route =
            crate::rules::object_route(write.map(|(_, generation, fenced)| (generation, fenced)));
        if route == ObjectRoute::Download {
            url.path_segments_mut()
                .map_err(|_| DocumentError::Unavailable)?
                .push("download");
        }
        url.query_pairs_mut().append_pair("key", key);
        if let (
            Some((sha, _, _)),
            ObjectRoute::Upload {
                fenced,
                generation,
                recreate,
            },
        ) = (write, route)
        {
            if fenced {
                url.path_segments_mut()
                    .map_err(|_| DocumentError::Unavailable)?
                    .push("fenced-v2");
            }
            url.query_pairs_mut()
                .append_pair("contentType", "text/markdown; charset=utf-8")
                .append_pair("mutationGeneration", &generation.to_string())
                .append_pair("contentSha256", sha);
            if recreate {
                url.query_pairs_mut().append_pair("allowRecreate", "true");
            }
        }
        Ok(url)
    }
    // formal: blocked — reqwest::RequestBuilder::send supplies transport and HTTP outcomes. StorageToken::current issues or refreshes the credential. storage_transport selects the configured transport. storage_http_outcome classifies the observed status using the operation’s remaining credential replay. storage_deadline checks the observed clock.
    async fn send(
        &self,
        method: Method,
        url: url::Url,
        body: Option<Vec<u8>>,
        replay: &mut CredentialReplay,
        deadline: Instant,
    ) -> Result<Response, RequestFailure> {
        let transport = storage_transport(self.config.resilience_enabled);
        if transport == StorageTransport::Legacy {
            return self.legacy_send(method, url, body).await;
        }
        ensure_budget(deadline)?;
        let (mut token, mut generation) = self.token.current(None).await?;
        loop {
            // Timeout polls its inner future first. Do not enqueue a request
            // when a token or retry delay becomes ready at an expired deadline.
            ensure_budget(deadline)?;
            let mut request = self
                .http
                .request(method.clone(), url.clone())
                .bearer_auth(token.as_str());
            if let Some(body) = &body {
                request = request
                    .header("content-type", "text/markdown; charset=utf-8")
                    .body(body.clone());
            }
            let response = request.send().await?;
            match storage_http_outcome(transport, *replay, response.status().as_u16()) {
                StorageHttpOutcome::Accept => return Ok(response),
                StorageHttpOutcome::Refresh(used) => {
                    ensure_budget(deadline)?;
                    *replay = used;
                    (token, generation) = self.token.current(Some(generation)).await?;
                }
                StorageHttpOutcome::Refuse { error, retryable } => {
                    return Err(RequestFailure { error, retryable });
                }
            }
        }
    }
}
#[derive(Deserialize)]
struct StoredReply {
    data: StoredMetadata,
    error: Option<serde_json::Value>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredMetadata {
    key: String,
    content_length: u64,
    generation: u64,
    digest: String,
    fence_version: u64,
}

impl StorageDocuments {
    // formal: blocked — reqwest supplies the HTTP response and serde_json::from_slice decodes the upload receipt. upload_confirmation checks the decoded key, length, generation, digest and fence in telemetry order. metrics and tracing receive each mismatch.
    async fn put_object(
        &self,
        key: &str,
        bytes: Vec<u8>,
        generation: u64,
        require_frame: bool,
        deadline: Instant,
    ) -> Result<(), DocumentError> {
        crate::rules::storage_upload_admission(bytes.len(), generation, None)?;
        let sha = digest(&bytes);
        crate::rules::storage_upload_admission(
            bytes.len(),
            generation,
            Some((key.as_bytes(), sha.as_bytes())),
        )?;
        let size = bytes.len() as u64;
        let mut replay = CredentialReplay::Available;
        let response = self
            .send(
                Method::POST,
                self.object_url(key, Some((&sha, generation, require_frame)))?,
                Some(bytes),
                &mut replay,
                deadline,
            )
            .await
            .map_err(|failure| failure.error)?;
        let receipt: StoredReply = serde_json::from_slice(&bounded(response, 16 * 1024).await?)
            .map_err(|_| DocumentError::Corrupt)?;
        let (errors, decision) = crate::rules::upload_confirmation(
            receipt.error.is_some(),
            (
                &receipt.data.key,
                receipt.data.content_length,
                receipt.data.generation,
                &receipt.data.digest,
            ),
            (key, size, generation, &sha),
            require_frame,
            receipt.data.fence_version,
        )?;
        for (field, wrong) in ["key", "length", "generation", "digest", "fence"]
            .into_iter()
            .zip(errors)
        {
            if wrong && self.config.resilience_enabled {
                metrics::counter!("cma_document_storage_receipt_mismatch_total", "field" => field)
                    .increment(1);
                tracing::warn!(target: "cma::document_storage", parent: None, field, "document storage receipt mismatch");
            }
        }
        decision
    }
    // formal: blocked — reqwest reads and tokio::time::sleep use a live deadline, while Uuid::new_v4 supplies jitter. transport_retry_available checks the configured limit and retryable result. transport_retry_budget checks the actual remaining duration.
    async fn get_object(&self, key: &str, deadline: Instant) -> Result<Vec<u8>, DocumentError> {
        let url = self.object_url(key, None)?;
        let mut replay = CredentialReplay::Available;
        for attempt in 0..GET_TRANSPORT_ATTEMPTS {
            let result = async {
                read_body(
                    self.send(Method::GET, url.clone(), None, &mut replay, deadline)
                        .await?,
                    MAX_DOCUMENT_BYTES,
                )
                .await
            }
            .await;
            match result {
                Ok(body) => return Ok(body),
                Err(failure)
                    if crate::rules::transport_retry_available(
                        self.config.resilience_enabled,
                        failure.retryable,
                        attempt,
                        GET_TRANSPORT_ATTEMPTS,
                    ) && crate::rules::transport_retry_budget(
                        deadline
                            .saturating_duration_since(Instant::now())
                            .as_nanos(),
                    ) =>
                {
                    let random = uuid::Uuid::new_v4().as_u128() as u64;
                    tokio::time::sleep(Duration::from_millis(crate::rules::storage_get_jitter(
                        random,
                    )))
                    .await;
                }
                Err(failure) => return Err(failure.error),
            }
        }
        Err(DocumentError::Unavailable)
    }

    // formal: blocked — storage_write_access checks the observed read-only flag, then Instant::now supplies the deadline for tokio::time::timeout_at.
    async fn put_at_generation(
        &self,
        key: &str,
        bytes: Vec<u8>,
        generation: u64,
        require_frame: bool,
    ) -> Result<(), DocumentError> {
        crate::rules::storage_write_access(self.read_only)?;
        let deadline = Instant::now() + OPERATION_TIMEOUT;
        tokio::time::timeout_at(
            deadline,
            self.put_object(key, bytes, generation, require_frame, deadline),
        )
        .await
        .map_err(|_| DocumentError::Unavailable)?
    }
}

#[async_trait::async_trait]
impl DocumentBlobStore for StorageDocuments {
    // formal: no decision — Forward the initial generation and legacy frame flag to put_at_generation.
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), DocumentError> {
        self.put_at_generation(key, bytes, 1, false).await
    }

    // formal: blocked — The put_at_generation future uses the HTTP transport and deadline. upload_source_admission binds the original reservation to the actual body bytes.
    async fn put_source(
        &self,
        write: &DocumentSourceWrite,
        bytes: Vec<u8>,
    ) -> Result<(), DocumentError> {
        crate::rules::upload_source_admission(&write.source, &bytes)?;
        self.put_at_generation(
            &write.source.object_key(),
            bytes,
            write.generation(),
            write.fence.is_some(),
        )
        .await
    }

    // formal: blocked — Instant::now and tokio::time::timeout_at apply the configured deadline to get_object.
    async fn get(&self, key: &str) -> Result<Vec<u8>, DocumentError> {
        let deadline = Instant::now() + OPERATION_TIMEOUT;
        tokio::time::timeout_at(deadline, self.get_object(key, deadline))
            .await
            .map_err(|_| DocumentError::Unavailable)?
    }
}
struct RequestFailure {
    error: DocumentError,
    retryable: bool,
}
// formal: blocked — Instant supplies the clock ordering. storage_deadline checks strictly positive remaining time.
fn ensure_budget(deadline: Instant) -> Result<(), RequestFailure> {
    crate::rules::storage_deadline(Instant::now().cmp(&deadline)).map_err(Into::into)
}
impl From<DocumentError> for RequestFailure {
    // formal: no decision — Wrap the supplied DocumentError and mark it as nonretryable.
    fn from(error: DocumentError) -> Self {
        Self {
            error,
            retryable: false,
        }
    }
}
impl From<reqwest::Error> for RequestFailure {
    // formal: blocked — reqwest::Error::is_connect, is_timeout, is_request and is_body classify the transport failure.
    fn from(error: reqwest::Error) -> Self {
        Self {
            error: DocumentError::Unavailable,
            retryable: crate::rules::storage_retry_transport(
                error.is_connect(),
                error.is_timeout(),
                error.is_request(),
                error.is_body(),
            ),
        }
    }
}
// formal: no decision — Forward bounded reading and unwrap its domain error.
async fn bounded(response: Response, max: usize) -> Result<Vec<u8>, DocumentError> {
    read_body(response, max)
        .await
        .map_err(|failure| failure.error)
}
// formal: blocked — reqwest::Response::content_length and chunk supply the size hint and incoming packets. chunk_fits checks every retained size before append.
async fn read_body(mut response: Response, max: usize) -> Result<Vec<u8>, RequestFailure> {
    crate::rules::storage_announced_length(response.content_length(), max as u64)?;
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if !crate::rules::chunk_fits(body.len(), chunk.len(), max) {
            return Err(DocumentError::Corrupt.into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
// formal: core — Check a source path. | rules::document_path
fn valid_key(key: &str) -> bool {
    crate::rules::document_path(key.as_bytes(), false)
}

/// Existing deployments can roll out code before supplying the storage config.
/// No memory-only substitute ever claims that a document has been saved.
pub struct UnavailableDocuments;
#[async_trait::async_trait]
impl DocumentBlobStore for UnavailableDocuments {
    // formal: no decision — Return the fixed unavailable error for the unconfigured blob port.
    async fn put(&self, _: &str, _: Vec<u8>) -> Result<(), DocumentError> {
        Err(DocumentError::Unavailable)
    }
    // formal: no decision — Return the fixed unavailable error for the unconfigured blob port.
    async fn get(&self, _: &str) -> Result<Vec<u8>, DocumentError> {
        Err(DocumentError::Unavailable)
    }
}

#[cfg(test)]
#[path = "document_storage_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "document_storage_failure_tests.rs"]
mod failure_tests;

#[cfg(test)]
#[path = "document_storage_token_tests.rs"]
mod token_tests;

#[cfg(test)]
#[path = "document_storage_transport_tests.rs"]
mod transport_tests;

#[cfg(test)]
#[path = "document_storage_receipt_tests.rs"]
mod receipt_tests;

#[cfg(test)]
#[path = "document_storage_maintenance_tests.rs"]
mod maintenance_tests;

#[cfg(test)]
#[path = "document_storage_maintenance_retry_tests.rs"]
mod maintenance_retry_tests;

#[cfg(test)]
#[path = "document_storage_disabled_tests.rs"]
mod disabled_tests;
