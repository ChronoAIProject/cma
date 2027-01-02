use super::{model_rules::digest_encoded_roots, Result, REFUSED};
use layer3_adapter::{
    archive_source::Entry,
    permanent_custody::{digest, CustodyPolicy, ObjectReceipt},
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::rules::{
    archive_request, archive_request_roots, matches_exclusion_receipt, register_archive_roots,
    ArchiveRequestFacts, ExclusionBinding, ExclusionEvidence,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Root {
    pub role: String,
    pub path: PathBuf,
    pub device: u64,
    pub inode: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub format: u32,
    pub operation_id: String,
    pub sandbox_id: String,
    pub expected_revision: u64,
    pub source_sha256: String,
    pub retirement_intent_sha256: String,
    pub home_identity: String,
    pub cohort_sha256: String,
    pub epoch: u64,
    pub roots: Vec<Root>,
    pub exclusion_receipt: PathBuf,
    pub exclusion_sha256: String,
}
impl Request {
    // formal: core — Bind the archive request and require the pinned root set. | UUID and path boundary | Observe the canonical UUID and path components. register_archive_roots checks every observed role before archive_request_roots checks the components. | rules::archive_request
    pub fn validate(&self) -> Result<()> {
        let id = uuid::Uuid::parse_str(&self.operation_id).map_err(|_| REFUSED)?;
        let canonical_operation = id.to_string();
        archive_request(ArchiveRequestFacts {
            format: self.format,
            nil_operation: id.is_nil(),
            operation: &self.operation_id,
            canonical_operation: &canonical_operation,
            expected_revision: self.expected_revision,
            epoch: self.epoch,
            sandbox: self.sandbox_id.as_bytes(),
            home: self.home_identity.as_bytes(),
            source: self.source_sha256.as_bytes(),
            intent: self.retirement_intent_sha256.as_bytes(),
            cohort: self.cohort_sha256.as_bytes(),
            exclusion: self.exclusion_sha256.as_bytes(),
            roots: self.roots.len(),
            absolute_exclusion: self.exclusion_receipt.is_absolute(),
        })
        .map_err(|()| REFUSED)?;
        let roots: Vec<_> = self.roots.iter()
            .map(|root| (root.role.as_str(), root.path.is_absolute(), root.inode))
            .collect();
        let roles = register_archive_roots(&roots).ok_or(REFUSED)?;
        let parent_components: Vec<_> = self
            .roots
            .iter()
            .flat_map(|root| root.path.components())
            .map(|component| matches!(component, std::path::Component::ParentDir))
            .collect();
        archive_request_roots(roles, &parent_components).map_err(|()| REFUSED)
    }
    // formal: core — Hash the original JSON root list only when encoding succeeds. | Serde and SHA-256 | Serialize the same roots in order and hash the resulting bytes. | retirement_archive::model_rules::digest_encoded_roots
    pub fn roots_sha256(&self) -> Result<String> {
        digest_encoded_roots(serde_json::to_vec(&self.roots).ok(), |bytes: Vec<u8>| {
            digest(&bytes)
        })
        .ok_or(REFUSED)
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExclusionReceipt {
    pub format: u32,
    pub operation_id: String,
    pub sandbox_id: String,
    pub source_sha256: String,
    pub cohort_sha256: String,
    pub home_identity: String,
    pub roots_sha256: String,
    pub epoch: u64,
    pub qualified_at: String,
    pub expires_at: String,
    /// These identify release-owned provider/finality rehearsals; the command
    /// does not claim to implement or infer physical exclusion from their hashes.
    pub writer_matrix_sha256: String,
    pub provider_finality_sha256: String,
    pub physical_fence_sha256: String,
    pub retirement_intent_sha256: String,
}
impl ExclusionReceipt {
    // formal: core — Bind the release receipt to the original retirement request. | Serde and time boundary | Parse the three timestamps and obtain the retained root digest only after the receipt names the request. | rules::matches_exclusion_receipt
    pub fn require(&self, request: &Request, now: &str) -> Result<()> {
        let at = layer2_core::seconds_from_rfc3339(&self.qualified_at).ok_or(REFUSED)?;
        let end = layer2_core::seconds_from_rfc3339(&self.expires_at).ok_or(REFUSED)?;
        let now = layer2_core::seconds_from_rfc3339(now).ok_or(REFUSED)?;
        let observed = ExclusionBinding {
            operation: &self.operation_id,
            sandbox: &self.sandbox_id,
            source: &self.source_sha256,
            cohort: &self.cohort_sha256,
            home: &self.home_identity,
            intent: &self.retirement_intent_sha256,
            epoch: self.epoch,
        };
        let expected = ExclusionBinding {
            operation: &request.operation_id,
            sandbox: &request.sandbox_id,
            source: &request.source_sha256,
            cohort: &request.cohort_sha256,
            home: &request.home_identity,
            intent: &request.retirement_intent_sha256,
            epoch: request.epoch,
        };
        let evidence = ExclusionEvidence {
            format: self.format,
            qualified: at,
            expires: end,
            now,
            writer_matrix: self.writer_matrix_sha256.as_bytes(),
            provider_finality: self.provider_finality_sha256.as_bytes(),
            physical_fence: self.physical_fence_sha256.as_bytes(),
        };
        if matches_exclusion_receipt(expected, observed, evidence, || -> Result<bool> {
            Ok(self.roots_sha256 == request.roots_sha256()?)
        })? {
            Ok(())
        } else {
            Err(REFUSED)
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileRecord {
    pub role: String,
    pub entry: Entry,
    pub sha256: String,
    pub objects: Vec<ObjectReceipt>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseRecord {
    pub collection: String,
    pub documents: u64,
    pub bytes: u64,
    pub sha256: String,
    pub objects: Vec<ObjectReceipt>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub format: u32,
    pub operation_id: String,
    pub request_sha256: String,
    pub original_request: ObjectReceipt,
    pub original_source: ObjectReceipt,
    pub exclusion: ObjectReceipt,
    pub custody: CustodyPolicy,
    pub schema_sha256: String,
    #[serde(rename = "external")]
    pub external_objects: Vec<ExternalRecord>,
    pub files: Vec<FileRecord>,
    pub database: Vec<DatabaseRecord>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verification {
    pub format: u32,
    pub operation_id: String,
    pub manifest: ObjectReceipt,
    pub custody_sha256: String,
    pub objects: u64,
    pub files: u64,
    pub documents: u64,
    pub bytes: u64,
    pub restore_sha256: String,
}
// formal: core — Accept exactly 64 lowercase hexadecimal bytes. | UTF-8 bytes | Borrow the original string bytes for the existing digest grammar. | rules::lower_hex_64
pub fn hash(s: &str) -> bool {
    crate::rules::lower_hex_64(s.as_bytes())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalRecord {
    pub key: String,
    pub sha256: String,
    pub object: ObjectReceipt,
}
