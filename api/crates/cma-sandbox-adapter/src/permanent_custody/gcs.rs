use super::body_policy::{custody_body_chunk_allowed, custody_body_declaration_allowed};
use super::bucket_policy::{
    custody_bucket_allowed, custody_bucket_name_valid, CustodyBucketObservation,
};
use super::configuration_policy::custody_config_paths_allowed;
use super::key_policy::{custody_key_owner, custody_read_fields_allowed};
use super::object_policy::{custody_object_allowed, CustodyObjectObservation};
use super::permission_policy::custody_permissions_allowed;
use super::readback_policy::{
    custody_policy_matches, custody_readback_bytes_match, custody_receipt_matches,
};
use super::request_policy::{
    custody_bearer_text_allowed, custody_credential_path, custody_generation_query,
    custody_request_payload, custody_upload_path,
};
use super::upload_policy::{
    custody_http_success, custody_upload_authorized, custody_upload_disposition,
    CustodyUploadDisposition,
};
use super::*;
use crate::archive_source::private_file_policy::archive_evidence_matches;
use crate::archive_source::read_policy::archive_restore_length_matches;
use reqwest::{header::HeaderValue, Method, Response};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

const PERMISSIONS: &[&str] = &[
    "storage.buckets.get",
    "storage.objects.create",
    "storage.objects.get",
    "storage.objects.list",
    "storage.objects.getIamPolicy",
    "storage.objects.restore",
    "storage.objects.move",
    "storage.buckets.update",
    "storage.buckets.delete",
    "storage.buckets.setIamPolicy",
    "storage.objects.delete",
    "storage.objects.update",
    "storage.objects.setIamPolicy",
    "storage.objects.overrideUnlockedRetention",
    "storage.objects.setRetention",
];

pub struct GcsCustody {
    http: reqwest::Client,
    bucket: String,
    token_file: Option<PathBuf>,
    verifier_file: PathBuf,
    operation: String,
    origin: url::Url,
}
impl GcsCustody {
    #[cfg(test)]
    pub(super) fn test_origin(&mut self, origin: url::Url) {
        self.origin = origin;
    }
    // formal: core — Require the original operation, bucket and distinct absolute credential paths. | permanent_custody::configuration_policy::custody_config_paths_allowed
    pub fn new(
        bucket: String,
        operation: String,
        token_file: Option<PathBuf>,
        verifier_file: PathBuf,
    ) -> Result<Self> {
        key(&operation, b"validate")?;
        if !custody_bucket_name_valid(bucket.as_bytes()) {
            return Err(REFUSED);
        }
        let write_path = token_file.as_deref().map(path_components);
        let verify_path = path_components(&verifier_file);
        if !custody_config_paths_allowed(write_path.as_deref(), &verify_path) {
            return Err(REFUSED);
        }
        Ok(Self {
            http: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(120))
                .build()
                .map_err(|_| REFUSED)?,
            bucket,
            operation,
            token_file,
            verifier_file,
            origin: url::Url::parse("https://storage.googleapis.com/").map_err(|_| REFUSED)?,
        })
    }
    // formal: core — Use the checked upload prefix and exact operation before appending the encoded key. | permanent_custody::key_policy::custody_key_owner
    fn url(&self, upload: bool, key: Option<&str>) -> Result<url::Url> {
        let mut url = self.origin.clone();
        let mut parts = url.path_segments_mut().map_err(|_| REFUSED)?;
        parts.clear();
        if let Some(prefix) = custody_upload_path(upload) {
            parts.push(prefix);
        }
        parts.extend(["storage", "v1", "b", &self.bucket]);
        if let Some(key) = key {
            let (operation, _) = parse_key(key)?;
            if !custody_key_owner(operation, &self.operation) {
                return Err(REFUSED);
            }
            parts.extend(["o", key]);
        }
        drop(parts);
        Ok(url)
    }
    // formal: core — Open the checked credential path and pass only the checked bearer text to HeaderValue. | permanent_custody::request_policy::custody_credential_path
    fn authorization(&self, writer: bool) -> Result<HeaderValue> {
        let file = custody_credential_path(writer, self.token_file.as_ref(), &self.verifier_file)
            .ok_or(REFUSED)?;
        let bytes = crate::archive_source::read_private_file(file, 16384).map_err(|_| REFUSED)?;
        let token = std::str::from_utf8(&bytes).map_err(|_| REFUSED)?.trim();
        if !custody_bearer_text_allowed(token.as_bytes()) {
            return Err(REFUSED);
        }
        let mut value = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| REFUSED)?;
        value.set_sensitive(true);
        Ok(value)
    }
    // formal: core — Attach the exact optional request bytes with their checked media type. | permanent_custody::request_policy::custody_request_payload
    async fn request(
        &self,
        method: Method,
        url: url::Url,
        body: Option<Vec<u8>>,
        writer: bool,
    ) -> Result<Response> {
        let mut request = self
            .http
            .request(method, url)
            .header(reqwest::header::AUTHORIZATION, self.authorization(writer)?);
        if let Some((content_type, body)) = custody_request_payload(body) {
            request = request
                .header(reqwest::header::CONTENT_TYPE, content_type)
                .body(body);
        }
        request.send().await.map_err(|_| REFUSED)
    }
    // formal: core — Require the checked HTTP status before decoding the bounded permission reply. | permanent_custody::upload_policy::custody_http_success
    async fn require_permissions(&self, writer: bool) -> Result<()> {
        let mut url = self.url(false, None)?;
        url.path_segments_mut()
            .map_err(|_| REFUSED)?
            .extend(["iam", "testPermissions"]);
        for permission in PERMISSIONS {
            url.query_pairs_mut().append_pair("permissions", permission);
        }
        {
            let response = self.request(Method::GET, url.clone(), None, writer).await?;
            if !custody_http_success(response.status().as_u16()) {
                return Err(REFUSED);
            }
            let response: Value = serde_json::from_slice(&bounded(response, 1024 * 1024).await?)
                .map_err(|_| REFUSED)?;
            let permissions = response["permissions"].as_array().ok_or(REFUSED)?;
            if !custody_permissions_allowed(
                permissions.len(),
                permissions.first().and_then(Value::as_str),
                permissions.get(1).and_then(Value::as_str),
                writer,
            ) {
                return Err(REFUSED);
            }
        }
        Ok(())
    }
    // formal: core — Read and decode a bounded JSON reply only after the checked HTTP status. | permanent_custody::upload_policy::custody_http_success
    async fn json(&self, url: url::Url) -> Result<Value> {
        let response = self.request(Method::GET, url, None, false).await?;
        if !custody_http_success(response.status().as_u16()) {
            return Err(REFUSED);
        }
        serde_json::from_slice(&bounded(response, 1024 * 1024).await?).map_err(|_| REFUSED)
    }
    // formal: core — Attach the supplied generation spelling to the checked object request. | permanent_custody::request_policy::custody_generation_query
    async fn object(&self, key: &str, generation: Option<&str>) -> Result<Value> {
        let mut url = self.url(false, Some(key))?;
        if let Some((field, value)) = custody_generation_query(generation) {
            url.query_pairs_mut().append_pair(field, value);
        }
        self.json(url).await
    }
    // formal: core — Bind the recorded receipt to exactly the admitted object observation. | permanent_custody::object_policy::custody_object_allowed
    fn receipt(
        &self,
        key: String,
        sha256: String,
        size: u64,
        value: &Value,
    ) -> Result<ObjectReceipt> {
        let generation = value["generation"].as_str().ok_or(REFUSED)?;
        let observed = CustodyObjectObservation {
            bucket: value["bucket"].as_str(),
            name: value["name"].as_str(),
            event_hold: value["eventBasedHold"].as_bool(),
            deleted_field: value.get("timeDeleted").is_some(),
            kms_field: value.get("kmsKeyName").is_some(),
            customer_encryption_field: value.get("customerEncryption").is_some(),
            size: value["size"].as_str().and_then(|v| v.parse().ok()),
            generation: generation.parse().ok(),
        };
        if !custody_object_allowed(observed, &self.bucket, &key, size) {
            return Err(REFUSED);
        }
        Ok(ObjectReceipt {
            key,
            generation: generation.into(),
            sha256,
            bytes: size,
        })
    }
}
#[async_trait::async_trait]
impl PermanentCustody for GcsCustody {
    // formal: core — Admit the live bucket policy before checking independent IAM. | permanent_custody::bucket_policy::custody_bucket_allowed
    async fn policy(&self) -> Result<CustodyPolicy> {
        let bucket = self.json(self.url(false, None)?).await?;
        let name = bucket["name"].as_str().ok_or(REFUSED)?;
        let operation = bucket["labels"]["cma-retirement-operation"]
            .as_str()
            .ok_or(REFUSED)?;
        let prevention = bucket["iamConfiguration"]["publicAccessPrevention"]
            .as_str()
            .ok_or(REFUSED)?;
        let metageneration = bucket["metageneration"].as_str().ok_or(REFUSED)?;
        let observed = CustodyBucketObservation {
            name,
            operation,
            default_hold: bucket["defaultEventBasedHold"].as_bool(),
            uniform_access: bucket["iamConfiguration"]["uniformBucketLevelAccess"]["enabled"]
                .as_bool(),
            prevention,
            encryption_key_present: bucket
                .get("encryption")
                .and_then(|value| value.get("defaultKmsKeyName"))
                .is_some(),
            lifecycle_rules: bucket
                .get("lifecycle")
                .and_then(|value| value.get("rule"))
                .map(|value| value.as_array().map(Vec::len)),
            metageneration: metageneration.parse().map_err(|_| REFUSED)?,
        };
        if !custody_bucket_allowed(observed, &self.bucket, &self.operation) {
            return Err(REFUSED);
        }
        self.require_permissions(false).await?;
        Ok(CustodyPolicy {
            format: 1,
            bucket: self.bucket.clone(),
            metageneration: metageneration.into(),
            permanent_hold: true,
            private_uniform_access: true,
            independent_read_only: true,
        })
    }
    // formal: core — Route the actual upload reply before reconciling exact content and custody. | permanent_custody::upload_policy::custody_upload_disposition
    async fn retain(&self, operation: &str, bytes: Vec<u8>) -> Result<ObjectReceipt> {
        if !custody_upload_authorized(operation, &self.operation, self.token_file.is_some()) {
            return Err(REFUSED);
        }
        let key = key(operation, &bytes)?;
        let sha256 = digest(&bytes);
        let size = bytes.len() as u64;
        let policy = self.policy().await?;
        self.require_permissions(true).await?;
        let mut url = self.url(true, None)?;
        url.path_segments_mut().map_err(|_| REFUSED)?.push("o");
        url.query_pairs_mut()
            .append_pair("uploadType", "media")
            .append_pair("name", &key)
            .append_pair("ifGenerationMatch", "0");
        // A lost reply may have committed. Reconcile exact content/hold below;
        // never retry without the generation-zero creation precondition.
        let reply = self
            .request(Method::POST, url, Some(bytes.clone()), true)
            .await
            .ok()
            .map(|response| (response.status().as_u16(), response));
        match custody_upload_disposition(reply) {
            CustodyUploadDisposition::Reconcile => {}
            CustodyUploadDisposition::BoundThenReconcile(response) => {
                bounded(response, 1024 * 1024).await?;
            }
            CustodyUploadDisposition::Refuse => return Err(REFUSED),
        }
        let object = self.object(&key, None).await?;
        let receipt = self.receipt(key, sha256, size, &object)?;
        let existing = self.read(&receipt).await?;
        if !archive_evidence_matches(&existing, &bytes) {
            return Err(REFUSED);
        }
        let actual_policy = self.policy().await?;
        if !custody_policy_matches((&policy).into(), (&actual_policy).into()) {
            return Err(REFUSED);
        }
        Ok(receipt)
    }
    // formal: core — Require the checked positive generation and exact readback receipt, length and digest. | permanent_custody::readback_policy::custody_receipt_matches
    async fn read(&self, receipt: &ObjectReceipt) -> Result<Vec<u8>> {
        let (_, key_digest) = parse_key(&receipt.key)?;
        if !custody_read_fields_allowed(
            key_digest,
            &receipt.sha256,
            receipt.generation.parse().ok(),
            receipt.bytes,
        ) {
            return Err(REFUSED);
        }
        let metadata = self.receipt(
            receipt.key.clone(),
            receipt.sha256.clone(),
            receipt.bytes,
            &self.object(&receipt.key, Some(&receipt.generation)).await?,
        )?;
        if !custody_receipt_matches(receipt.into(), (&metadata).into()) {
            return Err(REFUSED);
        }
        let mut url = self.url(false, Some(&receipt.key))?;
        url.query_pairs_mut()
            .append_pair("generation", &receipt.generation)
            .append_pair("alt", "media");
        let response = self.request(Method::GET, url, None, false).await?;
        if !custody_http_success(response.status().as_u16()) {
            return Err(REFUSED);
        }
        let bytes = bounded(response, receipt.bytes as usize).await?;
        let observed_length = bytes.len() as u64;
        let observed_digest =
            archive_restore_length_matches(observed_length, receipt.bytes).then(|| digest(&bytes));
        if !custody_readback_bytes_match(
            observed_length,
            receipt.bytes,
            observed_digest.as_deref(),
            &receipt.sha256,
        ) {
            return Err(REFUSED);
        }
        Ok(bytes)
    }
}
// formal: no decision — Borrow the original Unix path components without UTF-8 conversion.
fn path_components(path: &Path) -> Vec<&[u8]> {
    path.components()
        .map(|part| part.as_os_str().as_encoded_bytes())
        .collect()
}

// formal: core — Read HTTP body chunks under the checked declaration and chunk limits. | permanent_custody::body_policy::custody_body_declaration_allowed
async fn bounded(mut response: Response, limit: usize) -> Result<Vec<u8>> {
    if !custody_body_declaration_allowed(response.content_length(), limit as u64) {
        return Err(REFUSED);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| REFUSED)? {
        if !custody_body_chunk_allowed(bytes.len(), chunk.len(), limit) {
            return Err(REFUSED);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}
