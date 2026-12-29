//! Unverified object-maintenance contract, gated independently from online access.
use super::{
    bounded, ensure_budget, valid_key, Client, DocumentError, DocumentStorageConfig, Method,
    Response, StorageToken, CONNECT_TIMEOUT, OPERATION_TIMEOUT, REQUEST_TIMEOUT,
};
use crate::document_artifacts::{
    valid_document_blob_prefix, BlobDeletion, BlobMaintenanceError, BlobPage,
    DocumentBlobMaintenance, MAX_BLOB_CURSOR_BYTES, MAX_BLOB_PAGE_KEYS,
};
use crate::rules::{credential_replay, native_list_action, CredentialReplay, NativeListAction};
use reqwest::StatusCode;
use serde::Deserialize;
use std::{
    sync::Arc,
    time::{Duration, SystemTime},
};
use tokio::time::Instant;

mod fenced;
pub(crate) use fenced::ConfirmedDeletion;

// Provisional E1 scope names; storage-owner confirmation and NyxID grants are pending.
const MAINTENANCE_SCOPE: &str = "proxy object:read object:list object:delete";
const MAX_LIST_BYTES: usize = 256 * 1024;
const MAX_BUCKET_LIST_BYTES: usize = 4 * 1024 * 1024;

pub struct StorageMaintenance {
    http: Client,
    objects: url::Url,
    enabled: bool,
    pub(super) token: StorageToken,
}

impl StorageMaintenance {
    // formal: blocked — reqwest::ClientBuilder::build and url::Url::parse supply client and endpoint construction failures.
    pub fn new(config: DocumentStorageConfig, enabled: bool) -> Result<Arc<Self>, String> {
        let http = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .retry(reqwest::retry::never())
            .user_agent("cma-document-maintenance")
            .build()
            .map_err(|_| "document maintenance HTTP client could not be built")?;
        let origin = url::Url::parse(&config.platform_origin)
            .map_err(|_| "document maintenance origin is invalid")?;
        let objects = super::storage_objects_url(&config)?;
        let token = StorageToken::new(
            http.clone(),
            origin,
            config.client_id,
            config.client_secret,
            MAINTENANCE_SCOPE,
        );
        Ok(Arc::new(Self {
            http,
            objects,
            enabled,
            token,
        }))
    }

    // formal: no decision — Hash the canonical object namespace.
    pub fn namespace_sha256(&self) -> String {
        crate::document_artifacts::digest(self.objects.as_str().as_bytes())
    }

    // formal: blocked — reqwest::RequestBuilder::send supplies the first HTTP status, and StorageToken::current obtains a fresh credential after rejection. credential_replay consumes the single retry only on the observed 401. Instant supplies the request deadline comparison.
    async fn send(
        &self,
        method: Method,
        url: url::Url,
        deadline: Instant,
    ) -> Result<Response, BlobMaintenanceError> {
        let budget =
            || ensure_budget(deadline).map_err(|failure| BlobMaintenanceError::from(failure.error));
        budget()?;
        let (mut token, mut generation) = self.token.current(None).await?;
        let mut replay = CredentialReplay::Available;
        for _ in 0..2 {
            // A token becoming ready at an expired deadline must not start HTTP.
            budget()?;
            let response = self
                .http
                .request(method.clone(), url.clone())
                .bearer_auth(token.as_str())
                .send()
                .await
                .map_err(|_| BlobMaintenanceError::from(DocumentError::Unavailable))?;
            if let Some(used) = credential_replay(replay, response.status().as_u16()) {
                budget()?;
                replay = used;
                (token, generation) = self.token.current(Some(generation)).await?;
                continue;
            }
            return Ok(response);
        }
        Err(DocumentError::Unavailable.into())
    }

    // formal: blocked — reqwest::Response::status supplies the HTTP classification and url::Url::query_pairs_mut encodes the key. delete_http_status proves the exact 200/204/404 classification.
    async fn delete_object(
        &self,
        key: &str,
        deadline: Instant,
    ) -> Result<BlobDeletion, BlobMaintenanceError> {
        let mut url = self.objects.clone();
        url.query_pairs_mut().append_pair("key", key);
        let response = self.send(Method::DELETE, url, deadline).await?;
        match crate::rules::delete_http_status(response.status().as_u16()) {
            Some(true) => Ok(BlobDeletion::Deleted),
            Some(false) => Ok(BlobDeletion::Absent),
            _ => Err(unavailable(&response)),
        }
    }

    // formal: blocked — url::Url::path supplies the path for strip_suffix, and Url::set_path plus set_query build the bucket endpoint.
    fn bucket_url(&self) -> Option<url::Url> {
        let path = self.objects.path().strip_suffix("/objects")?;
        let mut url = self.objects.clone();
        url.set_path(path);
        url.set_query(None);
        Some(url)
    }

    // formal: blocked — serde_json::from_slice decodes the bucket payload, and Vec<String>::sort supplies the byte ordering. bucket_key, bucket_retention and bucket_cursor enforce prefix, uniqueness, exclusion at the cursor and continuation.
    async fn list_objects_from_bucket(
        &self,
        prefix: &str,
        cursor: Option<&str>,
        deadline: Instant,
    ) -> Result<BlobPage, BlobMaintenanceError> {
        let url = self.bucket_url().ok_or(DocumentError::Unavailable)?;
        let response = self.send(Method::GET, url, deadline).await?;
        if !response.status().is_success() {
            return Err(unavailable(&response));
        }
        let reply: BucketListReply =
            serde_json::from_slice(&bounded(response, MAX_BUCKET_LIST_BYTES).await?)
                .map_err(|_| DocumentError::Corrupt)?;
        if reply.error.is_some() {
            return Err(DocumentError::Corrupt.into());
        }
        let mut keys = Vec::new();
        for object in reply.data.objects {
            if crate::rules::bucket_key(object.key.as_bytes(), prefix.as_bytes())? {
                keys.push(object.key);
            }
        }
        keys.sort();
        let keys = crate::rules::bucket_retention(keys, cursor);
        let next = crate::rules::bucket_cursor(&keys).map(str::to_owned);
        let (keys, _) = crate::rules::page_window(keys, MAX_BLOB_PAGE_KEYS);
        if next
            .as_ref()
            .is_some_and(|n| n.len() > MAX_BLOB_CURSOR_BYTES)
        {
            return Err(DocumentError::Corrupt.into());
        }
        Ok(BlobPage { keys, next })
    }

    // formal: blocked — reqwest::Response::status supplies the status code to native_list_action, and serde_json::from_slice decodes the native page. blob_page checks actual native keys and cursor bounds.
    async fn list_objects(
        &self,
        prefix: &str,
        cursor: Option<&str>,
        deadline: Instant,
    ) -> Result<BlobPage, BlobMaintenanceError> {
        let mut url = self.objects.clone();
        url.query_pairs_mut()
            .append_pair("prefix", prefix)
            .append_pair("limit", &MAX_BLOB_PAGE_KEYS.to_string());
        if let Some(cursor) = cursor {
            url.query_pairs_mut().append_pair("cursor", cursor);
        }
        let response = self.send(Method::GET, url, deadline).await?;
        match native_list_action(response.status().as_u16()) {
            NativeListAction::BucketFallback => {
                return self
                    .list_objects_from_bucket(prefix, cursor, deadline)
                    .await;
            }
            NativeListAction::Refuse => return Err(unavailable(&response)),
            NativeListAction::Decode => {}
        }
        let reply: ListReply = serde_json::from_slice(&bounded(response, MAX_LIST_BYTES).await?)
            .map_err(|_| DocumentError::Corrupt)?;
        crate::rules::blob_page(
            reply.error.is_some(),
            &reply.data.keys,
            reply.data.next.as_ref().map(String::len),
            prefix.as_bytes(),
        )?;
        Ok(BlobPage {
            keys: reply.data.keys,
            next: reply.data.next,
        })
    }
}

#[async_trait::async_trait]
impl DocumentBlobMaintenance for StorageMaintenance {
    // formal: blocked — tokio::time::timeout_at bounds the delete future. document_path checks the object key; the deployment gate runs before the clock is sampled.
    async fn delete(&self, key: &str) -> Result<BlobDeletion, BlobMaintenanceError> {
        if !self.enabled {
            return Err(DocumentError::Unavailable.into());
        }
        if !valid_key(key) {
            return Err(DocumentError::Invalid.into());
        }
        let deadline = Instant::now() + OPERATION_TIMEOUT;
        tokio::time::timeout_at(deadline, self.delete_object(key, deadline))
            .await
            .map_err(|_| BlobMaintenanceError::from(DocumentError::Unavailable))?
    }

    // formal: blocked — tokio::time::timeout_at bounds the listing future. The deployed gate, document prefix and supplied cursor length are checked before that future.
    async fn list(
        &self,
        prefix: &str,
        cursor: Option<&str>,
    ) -> Result<BlobPage, BlobMaintenanceError> {
        if !self.enabled {
            return Err(DocumentError::Unavailable.into());
        }
        if !valid_document_blob_prefix(prefix)
            || cursor.is_some_and(|cursor| cursor.len() > MAX_BLOB_CURSOR_BYTES)
        {
            return Err(DocumentError::Invalid.into());
        }
        let deadline = Instant::now() + OPERATION_TIMEOUT;
        tokio::time::timeout_at(deadline, self.list_objects(prefix, cursor, deadline))
            .await
            .map_err(|_| BlobMaintenanceError::from(DocumentError::Unavailable))?
    }

    // formal: no decision — Return the configured deletion capability.
    fn deletion_supported(&self) -> bool {
        self.enabled
    }
}

#[derive(Deserialize)]
struct ListReply {
    data: ListData,
    error: Option<serde_json::Value>,
}
#[derive(Deserialize)]
struct ListData {
    keys: Vec<String>,
    next: Option<String>,
}
#[derive(Deserialize)]
struct BucketListReply {
    data: BucketListData,
    error: Option<serde_json::Value>,
}
#[derive(Deserialize)]
struct BucketListData {
    objects: Vec<BucketObject>,
}
#[derive(Deserialize)]
struct BucketObject {
    key: String,
}

// formal: blocked — reqwest::HeaderValue::to_str supplies the header text, httpdate::parse_http_date parses dates and SystemTime::now supplies the baseline. retry_delay limits the result to 429 and one hour.
fn unavailable(response: &Response) -> BlobMaintenanceError {
    let retry_after = if response.status() == StatusCode::TOO_MANY_REQUESTS {
        response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
                    value.parse::<u64>().ok().map(Duration::from_secs)
                } else {
                    httpdate::parse_http_date(value)
                        .ok()
                        .map(|at| at.duration_since(SystemTime::now()).unwrap_or_default())
                }
            })
    } else {
        None
    };
    let retry_after = crate::rules::retry_delay(
        response.status().as_u16(),
        retry_after.map(|delay| delay.as_nanos()),
    )
    .map(Duration::from_nanos);
    BlobMaintenanceError {
        error: DocumentError::Unavailable,
        retry_after,
    }
}
