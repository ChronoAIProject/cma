use std::sync::Arc;
use std::time::Duration;

use futures_util::StreamExt as _;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::OnceCell;

use super::reclaimer::CapturedSandbox;
use super::{
    BatchSandboxReclaimer, Pagination, ProviderEndpoint, ProviderError, ProviderSandbox,
    ProviderSandboxRequest,
};
use crate::RuntimeHandle;

const API_KEY_HEADER: &str = "OPEN-SANDBOX-API-KEY";
const PROVIDER_TIMEOUT: Duration = Duration::from_secs(240);
const PROVIDER_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const PROVIDER_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const LIST_PAGE_SIZE: u32 = 100;
const LIST_PAGE_LIMIT: u32 = 50;

#[derive(Debug, Deserialize)]
struct Listing {
    #[serde(default)]
    items: Vec<ProviderSandbox>,
    #[serde(default)]
    pagination: Option<Pagination>,
}

#[derive(Clone)]
pub(crate) enum ProviderDeleteTarget {
    Fenced {
        reclaimer: Box<BatchSandboxReclaimer>,
        captured: CapturedSandbox,
    },
    Unfenced(RuntimeHandle),
}

/// Thin client over the OpenSandbox lifecycle API.
#[derive(Clone)]
pub struct SandboxClient {
    base_url: String,
    api_key: Arc<str>,
    http: reqwest::Client,
    reclaimer: Option<BatchSandboxReclaimer>,
    cleanup_authority: Option<Arc<OnceCell<()>>>,
}

impl SandboxClient {
    pub(crate) fn finality_reclaimer(&self) -> crate::Result<&BatchSandboxReclaimer> {
        self.require_cleanup_authority()?;
        self.reclaimer.as_ref().ok_or_else(|| {
            crate::AdapterError::Unsupported("fenced provider finality is not configured".into())
        })
    }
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
            reclaimer: None,
            cleanup_authority: None,
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(super) fn with_reclaimer(mut self, reclaimer: BatchSandboxReclaimer) -> Self {
        self.reclaimer = Some(reclaimer);
        self.cleanup_authority = None;
        self
    }

    /// Defer the cleanup authority check to the supervisor of this client.
    #[must_use]
    pub fn with_deferred_cleanup_authority(mut self, reclaimer: BatchSandboxReclaimer) -> Self {
        self.reclaimer = Some(reclaimer);
        self.cleanup_authority = Some(Arc::new(OnceCell::new()));
        self
    }

    pub async fn verify_cleanup_authority(&self) -> Result<(), ProviderError> {
        let (Some(authority), Some(reclaimer)) = (&self.cleanup_authority, &self.reclaimer) else {
            return Err(ProviderError::Unreachable(
                "deferred OpenSandbox cleanup authority is not configured".into(),
            ));
        };
        authority
            .get_or_try_init(|| reclaimer.preflight_cleanup_authority())
            .await?;
        Ok(())
    }

    fn require_cleanup_authority(&self) -> Result<(), ProviderError> {
        if self
            .cleanup_authority
            .as_ref()
            .is_some_and(|proof| proof.get().is_none())
        {
            return Err(ProviderError::Unreachable(
                "OpenSandbox cleanup authority verification is pending".into(),
            ));
        }
        Ok(())
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn auth_header(&self) -> (&'static str, &str) {
        (API_KEY_HEADER, &self.api_key)
    }

    pub async fn create(
        &self,
        request: &ProviderSandboxRequest,
    ) -> Result<ProviderSandbox, ProviderError> {
        self.create_receipted(request)
            .await
            .map(|(sandbox, _)| sandbox)
    }

    pub(crate) async fn create_receipted(
        &self,
        request: &ProviderSandboxRequest,
    ) -> Result<(ProviderSandbox, String), ProviderError> {
        self.require_cleanup_authority()?;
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

    pub async fn get(&self, id: &str) -> Result<ProviderSandbox, ProviderError> {
        self.require_cleanup_authority()?;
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

    pub async fn endpoint(&self, id: &str, port: u16) -> Result<ProviderEndpoint, ProviderError> {
        self.require_cleanup_authority()?;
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
    pub async fn list(&self) -> Result<Vec<ProviderSandbox>, ProviderError> {
        self.require_cleanup_authority()?;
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
            if !status.is_success() {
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
            let has_next = listing
                .pagination
                .as_ref()
                .is_some_and(|page| page.has_next_page);
            let page_size = listing
                .pagination
                .as_ref()
                .map_or(LIST_PAGE_SIZE, |page| page.page_size);
            for sandbox in &mut listing.items {
                super::metadata::decode(&mut sandbox.metadata);
            }
            answer.extend(listing.items);
            if !has_next {
                return Ok(answer);
            }
            if pages_read == LIST_PAGE_LIMIT {
                return Err(ProviderError::Incomplete {
                    pages: pages_read,
                    page_size,
                });
            }
        }
        unreachable!("bounded provider pagination always returns")
    }

    pub(crate) async fn capture_delete_target(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<ProviderDeleteTarget>, ProviderError> {
        self.require_cleanup_authority()?;
        let Some(reclaimer) = &self.reclaimer else {
            return Ok(Some(ProviderDeleteTarget::Unfenced(handle.clone())));
        };
        Ok(reclaimer
            .capture(handle)
            .await?
            .map(|captured| ProviderDeleteTarget::Fenced {
                reclaimer: Box::new(reclaimer.clone()),
                captured,
            }))
    }

    pub(crate) async fn delete_captured(
        &self,
        target: ProviderDeleteTarget,
    ) -> Result<(), ProviderError> {
        self.require_cleanup_authority()?;
        match target {
            ProviderDeleteTarget::Fenced {
                reclaimer,
                captured,
            } => reclaimer.delete(captured).await,
            ProviderDeleteTarget::Unfenced(handle) => self.delete_unfenced(&handle).await,
        }
    }

    pub async fn delete(&self, handle: &RuntimeHandle) -> Result<(), ProviderError> {
        let Some(target) = self.capture_delete_target(handle).await? else {
            return Ok(());
        };
        self.delete_captured(target).await
    }

    async fn delete_unfenced(&self, handle: &RuntimeHandle) -> Result<(), ProviderError> {
        let url = format!("{}/v1/sandboxes/{}", self.base_url, handle.0);
        let response = self
            .http
            .delete(&url)
            .header(API_KEY_HEADER, self.api_key.as_ref())
            .send()
            .await
            .map_err(|error| ProviderError::Unreachable(format!("DELETE {url}: {error}")))?;
        let status = response.status();
        if status.is_success() || status == reqwest::StatusCode::NOT_FOUND {
            return Ok(());
        }
        let (_, body) = bounded_body(response).await?;
        Err(ProviderError::Rejected {
            status: status.as_u16(),
            detail: truncate(&String::from_utf8_lossy(&body)),
        })
    }
}

async fn decode_sandbox(response: reqwest::Response) -> Result<ProviderSandbox, ProviderError> {
    let mut sandbox: ProviderSandbox = decode(response).await?;
    super::metadata::decode(&mut sandbox.metadata);
    Ok(sandbox)
}

async fn decode<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, ProviderError> {
    let (status, body) = bounded_body(response).await?;
    decode_body(status, &body)
}

fn decode_body<T: serde::de::DeserializeOwned>(
    status: reqwest::StatusCode,
    body: &[u8],
) -> Result<T, ProviderError> {
    if !status.is_success() {
        return Err(ProviderError::Rejected {
            status: status.as_u16(),
            detail: truncate(&String::from_utf8_lossy(body)),
        });
    }
    serde_json::from_slice(body).map_err(|error| ProviderError::Malformed(error.to_string()))
}

async fn bounded_body(
    response: reqwest::Response,
) -> Result<(reqwest::StatusCode, Vec<u8>), ProviderError> {
    let status = response.status();
    if response
        .content_length()
        .is_some_and(|length| length > PROVIDER_RESPONSE_BYTES as u64)
    {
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
        if bytes.len().saturating_add(chunk.len()) > PROVIDER_RESPONSE_BYTES {
            return Err(ProviderError::Malformed(
                "provider response exceeded the size limit".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((status, bytes))
}

fn truncate(body: &str) -> String {
    const MAX_CHARS: usize = 300;
    let mut chars = body.chars();
    let prefix: String = chars.by_ref().take(MAX_CHARS).collect();
    if chars.next().is_some() {
        format!("{prefix}...")
    } else {
        prefix
    }
}
