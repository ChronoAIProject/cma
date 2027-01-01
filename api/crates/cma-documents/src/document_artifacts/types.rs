use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("types_spec.rs");

#[cfg(test)]
pub(super) use crate::rules::MAX_METADATA_BYTES;
pub use crate::rules::{
    CreateDocumentComment, CreateDocumentLink, DocumentAccess, DocumentComment, DocumentError,
    DocumentLink, DocumentMutation, DocumentPermission, DocumentRevision, DocumentShare,
    DocumentShareView, DocumentView, GrantDocument, StoredLink, StoredRevision, UpdateDocument,
    MAX_COMMENTS, MAX_DOCUMENT_BYTES, MAX_DOCUMENT_PAGE, MAX_GRANTS, MAX_LINKS, MAX_RECEIPTS,
    MAX_REVISIONS,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentShareRecipient {
    pub subject: crate::SubjectId,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentSource {
    pub id: String,
    pub revision: u64,
    pub markdown: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentPage<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateDocument {
    pub title: String,
    pub markdown: String,
    pub origin_agent_id: Option<String>,
}
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
#[derive(Debug, Clone, Default)]
pub struct DocumentQuery {
    pub limit: Option<u16>,
    pub cursor: Option<String>,
    pub q: Option<String>,
    pub scope: Option<String>,
}
impl DocumentQuery {
    /// Rule — Use the requested page size, defaulting to 25 when omitted.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures query_limit_result(self, result)))]
    pub fn limit(&self) -> usize {
        crate::rules::page_size(self.limit)
    }
    /// Rule — Validate the supplied limit, cursor, text and scope together.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures query_fields_result(self, result)))]
    pub fn validate(&self) -> Result<(), DocumentError> {
        crate::rules::checked_query(
            self.limit,
            match &self.cursor {
                Some(value) => Some(value.as_str()),
                None => None,
            },
            match &self.q {
                Some(value) => Some(value.as_str()),
                None => None,
            },
            match &self.scope {
                Some(value) => Some(value.as_str()),
                None => None,
            },
        )
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone)]
pub struct DocumentReceipt {
    pub fingerprint: String,
    pub outcome: DocumentMutation,
}
/// Bounded aggregate; all policy edits and comments conflict on the same revision.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredDocument {
    /// Verified runtime publication authority; never accepted from a REST body.
    #[serde(default)]
    pub runtime_author_agent_id: Option<String>,
    pub metadata: DocumentView,
    pub title_search: String,
    pub revisions: Vec<StoredRevision>,
    pub shares: Vec<DocumentShare>,
    pub links: Vec<StoredLink>,
    pub comments: Vec<DocumentComment>,
    pub receipts: BTreeMap<String, DocumentReceipt>,
    pub creation_fingerprint: String,
}

/// Small policy projection for inventory queries; excludes history and receipts.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[derive(Debug, Clone)]
pub struct DocumentListing {
    pub metadata: DocumentView,
    pub shares: Vec<DocumentShare>,
}
impl DocumentListing {
    /// Rule — Expose the listed metadata only with the rights from the caller's own direct grant or ownership.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures listing_projection_result(self, subject, result)))]
    pub fn view(self, subject: &str) -> Result<DocumentView, DocumentError> {
        crate::rules::listing_view(self.metadata, &self.shares, subject)
    }
}

/// Rule — Apply the observed owner standing before projecting the original row.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures listed_owner_visibility_result(row, subject, erasing, result)))]
pub fn listed_owner_visibility(
    row: DocumentListing,
    subject: &str,
    erasing: bool,
) -> Result<Option<DocumentView>, DocumentError> {
    if erasing {
        return Ok(None);
    }
    crate::rules::visible_listing(erasing, row.view(subject))
}

/// Rule — The raw page contributes its exact prefix. The continuation is the last retained ID before visibility checks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures listing_page_result(rows@, limit, result)))]
#[allow(clippy::manual_map)] // The verifier checks the borrowed ID before copying it.
pub fn listing_page(
    rows: Vec<DocumentListing>,
    limit: usize,
) -> Result<(Vec<DocumentListing>, Option<String>), DocumentError> {
    let mut ids = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), ids.len() == index, listed_ids(rows@, ids@),
        decreases rows.len() - index
    ))]
    while index < rows.len() {
        ids.push(rows[index].metadata.id.as_str());
        index += 1;
    }
    let cursor = match crate::rules::raw_page(&ids, limit)? {
        Some(id) => Some(id.to_string()),
        None => None,
    };
    let (retained, _) = crate::rules::page_window(rows, limit);
    Ok((retained, cursor))
}

#[async_trait::async_trait]
pub trait DocumentStore: Send + Sync {
    async fn get(&self, id: &str) -> Result<Option<StoredDocument>, DocumentError>;
    /// Read the immutable owner-deletion receipt for this identity.
    // formal: no decision — Return no receipt for the default document port.
    async fn tombstone(
        &self,
        _id: &str,
    ) -> Result<Option<super::DocumentTombstone>, DocumentError> {
        Ok(None)
    }
    /// Atomically fence the live owner/revision and retain the deletion receipt.
    // formal: no decision — Return the fixed unavailable error for the default deletion port.
    async fn delete(
        &self,
        _owner: &str,
        _tombstone: &super::DocumentTombstone,
    ) -> Result<bool, DocumentError> {
        Err(DocumentError::Unavailable)
    }
    /// Insert exactly once; false means the deterministic identity already exists.
    async fn insert(&self, record: &StoredDocument) -> Result<bool, DocumentError>;
    /// Publish a new Document with its reserved source on stores that track publication.
    /// False asks the caller to resolve the response from the persisted creation.
    // formal: no decision — Forward the record to the ordinary store when using the default port.
    async fn insert_source(
        &self,
        record: &StoredDocument,
        _source: &super::DocumentSourceWrite,
    ) -> Result<bool, DocumentError> {
        self.insert(record).await
    }
    /// Replace only the same owner/id at the exact revision; never upsert.
    async fn compare_exchange(
        &self,
        expected_revision: u64,
        record: &StoredDocument,
    ) -> Result<bool, DocumentError>;
    /// Publish a Markdown edit with its reserved source and exact operation receipt.
    /// False asks the caller to reload the aggregate and check its durable receipt.
    // formal: no decision — Forward the revision and record to the ordinary store when using the default port.
    async fn compare_exchange_source(
        &self,
        expected_revision: u64,
        record: &StoredDocument,
        _source: &super::DocumentSourceWrite,
        _receipt_key: &str,
    ) -> Result<bool, DocumentError> {
        self.compare_exchange(expected_revision, record).await
    }
    /// Persist a grant while checking the recipient at the same atomic boundary.
    // formal: no decision — Forward the revision and record to the ordinary store when using the default port.
    async fn compare_exchange_grant(
        &self,
        expected_revision: u64,
        record: &StoredDocument,
        _recipient: &str,
    ) -> Result<bool, DocumentError> {
        self.compare_exchange(expected_revision, record).await
    }
    /// Owner or explicit recipient grants only; links never make a document searchable.
    /// Return ordered limit+1 matching rows after the cursor.
    async fn list(
        &self,
        subject: &str,
        query: &DocumentQuery,
    ) -> Result<Vec<DocumentListing>, DocumentError>;
}
#[async_trait::async_trait]
pub trait DocumentBlobStore: Send + Sync {
    /// Write immutable content at the server-generated content-addressed key.
    async fn put(&self, key: &str, bytes: Vec<u8>) -> Result<(), DocumentError>;
    // formal: blocked — DocumentBlobStore::put is a dynamically dispatched future. legacy_blob_write checks the supplied generation before dispatch.
    async fn put_source(
        &self,
        write: &super::DocumentSourceWrite,
        bytes: Vec<u8>,
    ) -> Result<(), DocumentError> {
        crate::rules::legacy_blob_write(write.generation())?;
        self.put(&write.source.object_key(), bytes).await
    }
    /// Implementations must bound reads at MAX_DOCUMENT_BYTES and never follow caller URLs.
    async fn get(&self, key: &str) -> Result<Vec<u8>, DocumentError>;
}
// formal: core — Strip the required prefix and check the 32-byte suffix. | rules::id_bytes
pub fn valid_id(value: &str, prefix: &str) -> bool {
    crate::rules::id_bytes(value.as_bytes(), prefix.as_bytes())
}
// formal: no decision — Encode the digest of the supplied bytes.
pub fn digest(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}
// formal: blocked — serde_json::to_vec executes the caller-supplied Serialize implementation. Encode failure becomes Invalid before SHA-256 receives any bytes.
pub(crate) fn fingerprint(value: &impl Serialize) -> Result<String, DocumentError> {
    Ok(digest(
        &serde_json::to_vec(value).map_err(|_| DocumentError::Invalid)?,
    ))
}
// formal: no decision — Format the requested identity using the supplied parts.
pub(crate) fn identity(prefix: &str, parts: &[&str]) -> String {
    let value = serde_json::to_vec(parts).expect("string tuple serializes");
    format!(
        "{prefix}{}",
        uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, &value).simple()
    )
}
// formal: core — Supply the subject byte length and control character observation. | rules::subject_text
pub(crate) fn valid_subject(v: &str) -> bool {
    crate::rules::subject_text(v)
}
// formal: core — Supply the byte length, trimmed visibility and control character observation. | rules::title_text
pub(crate) fn valid_title(v: &str) -> bool {
    crate::rules::title_text(v)
}
// formal: core — Supply the source byte length and NUL observation. | rules::markdown_bytes
pub(crate) fn valid_markdown(v: &str) -> bool {
    crate::rules::markdown_bytes(v.as_bytes())
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for DocumentQuery { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for DocumentQuery { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for DocumentListing { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for DocumentListing { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
