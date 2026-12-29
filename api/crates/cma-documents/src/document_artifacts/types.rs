use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[cfg(test)]
pub(super) use crate::rules::MAX_METADATA_BYTES;
pub use crate::rules::{
    DocumentAccess, DocumentError, DocumentPermission, MAX_COMMENTS, MAX_DOCUMENT_BYTES,
    MAX_DOCUMENT_PAGE, MAX_GRANTS, MAX_LINKS, MAX_RECEIPTS, MAX_REVISIONS,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentShareRecipient {
    pub subject: crate::SubjectId,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentView {
    pub id: String,
    pub owner_subject: String,
    pub title: String,
    pub revision: u64,
    pub source_revision: u64,
    pub sha256: String,
    pub size_bytes: u64,
    pub created_at: String,
    pub updated_at: String,
    pub origin_agent_id: Option<String>,
    pub access: DocumentAccess,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentRevision {
    pub revision: u64,
    pub title: String,
    pub sha256: String,
    pub size_bytes: u64,
    pub created_at: String,
    pub author_subject: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentSource {
    pub id: String,
    pub revision: u64,
    pub markdown: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentComment {
    pub id: String,
    pub author_subject: String,
    pub body: String,
    pub document_revision: u64,
    pub created_at: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentShare {
    pub subject: String,
    pub permission: DocumentPermission,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DocumentShareView {
    pub subject: String,
    pub permission: DocumentPermission,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentLink {
    pub id: String,
    pub permission: DocumentPermission,
    pub created_at: String,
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
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateDocument {
    pub expected_revision: u64,
    pub title: Option<String>,
    pub markdown: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrantDocument {
    pub expected_revision: u64,
    pub permission: DocumentPermission,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateDocumentLink {
    pub expected_revision: u64,
    pub permission: DocumentPermission,
    /// Caller-generated 256-bit random value. Only its digest is retained.
    pub token: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateDocumentComment {
    pub body: String,
    pub document_revision: Option<u64>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentQuery {
    pub limit: Option<u16>,
    pub cursor: Option<String>,
    pub q: Option<String>,
    pub scope: Option<String>,
}
impl DocumentQuery {
    // formal: core — Project the optional page limit from the query. | rules::page_size
    pub fn limit(&self) -> usize {
        crate::rules::page_size(self.limit)
    }
    // formal: blocked — Check query limit, cursor, text and scope.
    pub fn validate(&self) -> Result<(), DocumentError> {
        if crate::rules::page_limit(self.limit() as u16).is_err()
            || self.cursor.as_ref().is_some_and(|v| !valid_id(v, "doc_"))
            || self
                .q
                .as_ref()
                .is_some_and(|v| v.len() > 160 || v.chars().any(char::is_control))
            || self
                .scope
                .as_ref()
                .is_some_and(|v| !matches!(v.as_str(), "all" | "owned" | "shared"))
        {
            return Err(DocumentError::Invalid);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredRevision {
    pub metadata: DocumentRevision,
    pub object_key: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredLink {
    pub metadata: DocumentLink,
    pub token_sha256: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentReceipt {
    pub fingerprint: String,
    pub outcome: DocumentMutation,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentMutation {
    pub document: DocumentView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<DocumentComment>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<DocumentLink>,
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
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentListing {
    pub metadata: DocumentView,
    pub shares: Vec<DocumentShare>,
}
impl DocumentListing {
    // formal: blocked — Validate listing metadata and select owner or direct access.
    pub fn view(mut self, subject: &str) -> Result<DocumentView, DocumentError> {
        if !valid_id(&self.metadata.id, "doc_")
            || !valid_subject(&self.metadata.owner_subject)
            || !valid_title(&self.metadata.title)
            || self.shares.len() > MAX_GRANTS
        {
            return Err(DocumentError::Corrupt);
        }
        let owner = self.metadata.owner_subject == subject;
        let direct = self
            .shares
            .iter()
            .find(|s| s.subject == subject)
            .map(|s| s.permission);
        self.metadata.access = crate::rules::access(owner, direct, None)?;
        Ok(self.metadata)
    }
}

#[async_trait::async_trait]
pub trait DocumentStore: Send + Sync {
    async fn get(&self, id: &str) -> Result<Option<StoredDocument>, DocumentError>;
    /// Read the immutable owner-deletion receipt for this identity.
    // formal: blocked — Read and decode the current deletion receipt.
    async fn tombstone(
        &self,
        _id: &str,
    ) -> Result<Option<super::DocumentTombstone>, DocumentError> {
        Ok(None)
    }
    /// Atomically fence the live owner/revision and retain the deletion receipt.
    // formal: blocked — Apply the owner and revision fence before deletion.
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
    // formal: blocked — Require first-generation authority before using the default blob port.
    async fn put_source(
        &self,
        write: &super::DocumentSourceWrite,
        bytes: Vec<u8>,
    ) -> Result<(), DocumentError> {
        if write.generation() != 1 {
            return Err(DocumentError::Unavailable);
        }
        self.put(&write.source.object_key(), bytes).await
    }
    /// Implementations must bound reads at MAX_DOCUMENT_BYTES and never follow caller URLs.
    async fn get(&self, key: &str) -> Result<Vec<u8>, DocumentError>;
}
// formal: core — Strip the required prefix and check the 32-byte suffix. | rules::lower_hex
pub fn valid_id(value: &str, prefix: &str) -> bool {
    value
        .strip_prefix(prefix)
        .is_some_and(|suffix| crate::rules::lower_hex(suffix.as_bytes(), 32))
}
// formal: no decision — Encode the digest of the supplied bytes.
pub fn digest(value: &[u8]) -> String {
    format!("{:x}", Sha256::digest(value))
}
// formal: blocked — Reject failed serialization before hashing the request.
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
// formal: core — Supply the subject byte length and control character observation. | rules::valid_subject
pub(crate) fn valid_subject(v: &str) -> bool {
    crate::rules::valid_subject(v.len(), v.chars().any(char::is_control))
}
// formal: core — Supply the byte length, trimmed visibility and control character observation. | rules::valid_title
pub(crate) fn valid_title(v: &str) -> bool {
    crate::rules::valid_title(
        v.len(),
        !v.trim().is_empty(),
        v.chars().any(char::is_control),
    )
}
// formal: core — Supply the source byte length and NUL observation. | rules::valid_source
pub(crate) fn valid_markdown(v: &str) -> bool {
    crate::rules::valid_source(v.len(), v.len() <= MAX_DOCUMENT_BYTES && v.contains('\0'))
}
