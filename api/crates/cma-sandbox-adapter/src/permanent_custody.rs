//! Create-only GCS custody, independently verified with generation-pinned reads.
//! No update/delete/list-object API is exposed; admission rejects destructive IAM.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
pub type Result<T> = std::result::Result<T, &'static str>;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const REFUSED: &str = "permanent archive custody could not be verified";

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_OBJECT_BYTES: usize = 64 * 1024 * 1024;
pub mod body_policy;
pub mod bucket_policy;
pub mod configuration_policy;
mod gcs;
pub mod key_policy;
pub mod object_policy;
pub mod permission_policy;
pub mod readback_policy;
pub mod request_policy;
pub mod upload_policy;
pub use gcs::GcsCustody;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustodyPolicy {
    pub format: u32,
    pub bucket: String,
    pub metageneration: String,
    pub permanent_hold: bool,
    pub private_uniform_access: bool,
    pub independent_read_only: bool,
}
impl CustodyPolicy {
    // formal: core — Encode the original policy and hash the admitted bytes with sha2. | permanent_custody::readback_policy::custody_policy_digest_input
    pub fn sha256(&self) -> Result<String> {
        let bytes = readback_policy::custody_policy_digest_input(serde_json::to_vec(self))?;
        Ok(digest(&bytes))
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObjectReceipt {
    pub key: String,
    pub generation: String,
    pub sha256: String,
    pub bytes: u64,
}
impl<'a> From<&'a CustodyPolicy> for readback_policy::CustodyPolicyFields<'a> {
    // formal: no decision — Borrow each original field without transforming its contents.
    fn from(value: &'a CustodyPolicy) -> Self {
        Self {
            format: value.format,
            bucket: &value.bucket,
            metageneration: &value.metageneration,
            permanent_hold: value.permanent_hold,
            private_uniform_access: value.private_uniform_access,
            independent_read_only: value.independent_read_only,
        }
    }
}

impl<'a> From<&'a ObjectReceipt> for readback_policy::ObjectReceiptFields<'a> {
    // formal: no decision — Borrow each original field without transforming its contents.
    fn from(value: &'a ObjectReceipt) -> Self {
        Self {
            key: &value.key,
            generation: &value.generation,
            sha256: &value.sha256,
            bytes: value.bytes,
        }
    }
}
#[async_trait::async_trait]
pub trait PermanentCustody: Send + Sync {
    async fn policy(&self) -> Result<CustodyPolicy>;
    /// Create or reconcile the exact previously accepted content. Never replace.
    async fn retain(&self, operation: &str, bytes: Vec<u8>) -> Result<ObjectReceipt>;
    async fn read(&self, receipt: &ObjectReceipt) -> Result<Vec<u8>>;
}
// formal: no decision — Render the library SHA-256 output in the original lower-case hex form.
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
// formal: core — Render the object key only for the exact operation and bounded input. | permanent_custody::key_policy::custody_key_admitted
pub(super) fn key(operation: &str, bytes: &[u8]) -> Result<String> {
    let id = uuid::Uuid::parse_str(operation).map_err(|_| REFUSED)?;
    let size_allowed = body_policy::custody_body_declaration_allowed(
        Some(bytes.len() as u64),
        MAX_OBJECT_BYTES as u64,
    );
    if !key_policy::custody_key_admitted(operation, &id.to_string(), size_allowed) {
        return Err(REFUSED);
    }
    Ok(format!("retirement-v1/{operation}/{}", digest(bytes)))
}

// formal: core — Return the original key components only after the namespace, operation and digest checks. | permanent_custody::key_policy::custody_key_admitted
pub(super) fn parse_key(key: &str) -> Result<(&str, &str)> {
    let parts: Vec<_> = key.split('/').collect();
    let (operation, hash) = key_policy::custody_key_parts(&parts).ok_or(REFUSED)?;
    let id = uuid::Uuid::parse_str(operation).map_err(|_| REFUSED)?;
    let digest_allowed = cma_runtime_wire::provider_finality::digest(hash);
    if !key_policy::custody_key_admitted(operation, &id.to_string(), digest_allowed) {
        return Err(REFUSED);
    }
    Ok((operation, hash))
}

#[cfg(test)]
mod tests;
