use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt as _;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use cma_runtime_wire::runtime::RuntimeHandle;

use super::{
    model::{Pagination, ProviderEndpoint, ProviderError, ProviderSandbox, ProviderSandboxRequest},
    response_policy::{
        provider_body_chunk_allowed, provider_declared_length_allowed, provider_detail_prefix,
        provider_http_delete_complete, provider_http_success, provider_page_action,
        ProviderPageAction,
    },
};

const API_KEY_HEADER: &str = "OPEN-SANDBOX-API-KEY";
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(240);
const PROVIDER_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const LIST_PAGE_SIZE: u32 = 100;
const LIST_PAGE_LIMIT: u32 = 50;

#[derive(Debug, Deserialize)]
struct Listing {
    #[serde(default)]
    items: Vec<ProviderSandbox>,
    #[serde(default)]
    pagination: Option<Pagination>,
}

/// Thin client over the OpenSandbox lifecycle API.
#[derive(Clone)]
pub struct OpenSandboxHttp {
    base_url: String,
    api_key: Arc<str>,
    http: reqwest::Client,
}

impl OpenSandboxHttp {
    // formal: blocked — Construct the original provider transport. | reqwest and str::trim_end_matches | Keep the base URL, header credential, original timeouts and disabled redirect policy. | provider_http::provider_client_keeps_header_scope
    pub fn new(base_url: impl Into<String>, api_key: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            api_key: Arc::from(api_key.into()),
            http: reqwest::Client::builder()
                .timeout(PROVIDER_TIMEOUT)
                .connect_timeout(PROVIDER_CONNECT_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("provider HTTP client builds"),
        }
    }

    // formal: no decision — Borrow the configured provider URL.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    // formal: no decision — Borrow the original header name and credential.
    pub fn auth_header(&self) -> (&'static str, &str) {
        (API_KEY_HEADER, &self.api_key)
    }

    // formal: blocked — Submit the original provider request and hash the exact response bytes. | reqwest, Serde and SHA-256 | Validate volumes before POST and apply the bounded body and HTTP status rules before decoding and hashing the original reply. | provider_http::provider_create_preserves_the_original_response_bytes
    pub async fn create_receipted(
        &self,
        request: &ProviderSandboxRequest,
    ) -> Result<(ProviderSandbox, String), ProviderError> {
        request.validate_volumes()?;
        let url = format!("{}/v1/sandboxes", self.base_url);
        let mut wire_request = request.clone();
        super::metadata::encode(&mut wire_request.metadata);
        let response = self
            .http
            .post(&url)
            .header(API_KEY_HEADER, self.api_key.as_ref())
            .json(&wire_request)
            .send()
            .await
            .map_err(|error| ProviderError::Unreachable(format!("POST {url}: {error}")))?;
        let (status, body) = bounded_body(response).await?;
        let mut sandbox: ProviderSandbox = decode_body(status, &body)?;
        super::metadata::decode(&mut sandbox.metadata);
        Ok((sandbox, format!("{:x}", Sha256::digest(&body))))
    }

    // formal: blocked — Fetch the named provider Sandbox. | reqwest response and Serde | Preserve the original named GET and bounded body and status checks before accepting a Sandbox. | provider_http::provider_get_refuses_bad_status_and_oversize
    pub async fn get(&self, id: &str) -> Result<ProviderSandbox, ProviderError> {
        let url = format!("{}/v1/sandboxes/{id}", self.base_url);
        let response = self
            .http
            .get(&url)
            .header(API_KEY_HEADER, self.api_key.as_ref())
            .send()
            .await
            .map_err(|error| ProviderError::Unreachable(format!("GET {url}: {error}")))?;
        decode_sandbox(response).await
    }

    // formal: blocked — Fetch the published endpoint with its original proxy parameter. | reqwest response and Serde | Use the original target and run the same bounded body and status checks before decoding. | provider_http::provider_endpoint_uses_the_published_proxy_path
    pub async fn endpoint(&self, id: &str, port: u16) -> Result<ProviderEndpoint, ProviderError> {
        let url = format!(
            "{}/v1/sandboxes/{id}/endpoints/{port}?use_server_proxy=true",
            self.base_url
        );
        let response = self
            .http
            .get(&url)
            .header(API_KEY_HEADER, self.api_key.as_ref())
            .send()
            .await
            .map_err(|error| ProviderError::Unreachable(format!("GET {url}: {error}")))?;
        decode(response).await
    }

    /// Follow every advertised page or refuse the whole inventory.
    // formal: blocked — Read the complete provider inventory in order. | reqwest response and Serde | Apply the bounded body and HTTP status rules before decoding each page; provider_page_action refuses a continuation at the page limit. | provider_http::provider_listing_refuses_an_advertised_page_beyond_the_limit
    pub async fn list(&self) -> Result<Vec<ProviderSandbox>, ProviderError> {
        let mut answer = Vec::new();
        for pages_read in 1..=LIST_PAGE_LIMIT {
            let url = format!(
                "{}/v1/sandboxes?page={pages_read}&pageSize={LIST_PAGE_SIZE}",
                self.base_url
            );
            let response = self
                .http
                .get(&url)
                .header(API_KEY_HEADER, self.api_key.as_ref())
                .send()
                .await
                .map_err(|error| ProviderError::Unreachable(format!("GET {url}: {error}")))?;
            let (status, body) = bounded_body(response).await?;
            if !provider_http_success(status.as_u16()) {
                return Err(ProviderError::Rejected {
                    status: status.as_u16(),
                    detail: format!(
                        "listing sandboxes page {pages_read}: {}",
                        truncate(&String::from_utf8_lossy(&body))
                    ),
                });
            }
            let mut listing: Listing = serde_json::from_slice(&body).map_err(|error| {
                ProviderError::Malformed(format!(
                    "sandbox listing page {pages_read} not readable: {error}"
                ))
            })?;
            let advertised = listing
                .pagination
                .as_ref()
                .map(|page| (page.has_next_page, page.page_size));
            for sandbox in &mut listing.items {
                super::metadata::decode(&mut sandbox.metadata);
            }
            answer.extend(listing.items);
            match provider_page_action(pages_read, LIST_PAGE_LIMIT, advertised) {
                ProviderPageAction::Complete => return Ok(answer),
                ProviderPageAction::Continue => {}
                ProviderPageAction::Incomplete { pages, page_size } => {
                    return Err(ProviderError::Incomplete { pages, page_size });
                }
            }
        }
        unreachable!("bounded provider pagination always returns")
    }

    // formal: blocked — Send the existing unfenced provider DELETE. | reqwest response | provider_http_delete_complete accepts only 2xx and 404 before body reads and the same bounded rejection body supplies the other statuses. | provider_http::provider_delete_uses_http_status_without_reading_success_bodies
    pub async fn delete_unfenced(&self, handle: &RuntimeHandle) -> Result<(), ProviderError> {
        let url = format!("{}/v1/sandboxes/{}", self.base_url, handle.0);
        let response = self
            .http
            .delete(&url)
            .header(API_KEY_HEADER, self.api_key.as_ref())
            .send()
            .await
            .map_err(|error| ProviderError::Unreachable(format!("DELETE {url}: {error}")))?;
        let status = response.status();
        if provider_http_delete_complete(status.as_u16()) {
            return Ok(());
        }
        let (_, body) = bounded_body(response).await?;
        Err(ProviderError::Rejected {
            status: status.as_u16(),
            detail: truncate(&String::from_utf8_lossy(&body)),
        })
    }
}

// formal: blocked — Decode and restore the original Sandbox metadata. | reqwest, Serde and provider metadata decoding | Run the bounded response validation before accepting the typed Sandbox. | provider_http::provider_get_refuses_bad_status_and_oversize
async fn decode_sandbox(response: reqwest::Response) -> Result<ProviderSandbox, ProviderError> {
    let mut sandbox: ProviderSandbox = decode(response).await?;
    super::metadata::decode(&mut sandbox.metadata);
    Ok(sandbox)
}

// formal: blocked — Read once and decode the same status and body. | reqwest response and Serde | Preserve byte bounds before status classification and typed decoding. | provider_http::provider_endpoint_uses_the_published_proxy_path
async fn decode<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, ProviderError> {
    let (status, body) = bounded_body(response).await?;
    decode_body(status, &body)
}

// formal: blocked — Decode only successful provider replies. | reqwest status projection and Serde | Use provider_http_success on the actual status and preserve the exact bounded rejection detail. | provider_http::provider_get_refuses_bad_status_and_oversize
fn decode_body<T: serde::de::DeserializeOwned>(
    status: reqwest::StatusCode,
    body: &[u8],
) -> Result<T, ProviderError> {
    if !provider_http_success(status.as_u16()) {
        return Err(ProviderError::Rejected {
            status: status.as_u16(),
            detail: truncate(&String::from_utf8_lossy(body)),
        });
    }
    serde_json::from_slice(body).map_err(|error| ProviderError::Malformed(error.to_string()))
}

// formal: blocked — Read response bytes within the original hard limit. | reqwest response and byte stream | Check declaration before polling, check every actual chunk before append and preserve read failures. | provider_http::provider_stream_body_keeps_the_exact_size_limit
async fn bounded_body(
    response: reqwest::Response,
) -> Result<(reqwest::StatusCode, Vec<u8>), ProviderError> {
    let status = response.status();
    if !provider_declared_length_allowed(response.content_length()) {
        return Err(ProviderError::Malformed(
            "provider response exceeded the size limit".into(),
        ));
    }
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| {
            ProviderError::Unreachable(format!("reading provider response: {error}"))
        })?;
        if !provider_body_chunk_allowed(bytes.len(), chunk.len()) {
            return Err(ProviderError::Malformed(
                "provider response exceeded the size limit".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((status, bytes))
}

// formal: core — Render the exact checked prefix and original ellipsis. | provider::response_policy::provider_detail_prefix
fn truncate(body: &str) -> String {
    let (prefix, suffix) = provider_detail_prefix(body);
    let mut detail: String = prefix.into_iter().collect();
    detail.push_str(suffix);
    detail
}
