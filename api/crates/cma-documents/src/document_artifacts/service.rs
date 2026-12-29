use super::*;
use crate::{Caller, Capability};
use std::sync::Arc;
use std::time::Duration;

pub struct DocumentService {
    pub(super) standing: Option<Arc<dyn DocumentAccountStanding>>,
    pub(super) directory: Option<Arc<dyn DocumentRecipientDirectory>>,
    pub(super) store: Arc<dyn DocumentStore>,
    pub(super) blobs: Arc<dyn DocumentBlobStore>,
    pub(super) revocation_reserve_enabled: bool,
    pub(super) quota: Option<Arc<dyn DocumentQuotaStore>>,
    pub(super) deletion_enabled: bool,
}
impl DocumentService {
    // formal: no decision — Construct the supplied ports and their initial settings.
    pub fn new(store: Arc<dyn DocumentStore>, blobs: Arc<dyn DocumentBlobStore>) -> Arc<Self> {
        Self::with_revocation_reserve(store, blobs, false)
    }
    /// Enable only after this compatible reader is the deployed rollback target.
    // formal: no decision — Pass the revocation setting to the service constructor.
    pub fn with_revocation_reserve(
        store: Arc<dyn DocumentStore>,
        blobs: Arc<dyn DocumentBlobStore>,
        enabled: bool,
    ) -> Arc<Self> {
        Self::with_storage_quota(store, blobs, enabled, None)
    }
    // formal: no decision — Initialize the document service and its supplied quota port.
    pub fn with_storage_quota(
        store: Arc<dyn DocumentStore>,
        blobs: Arc<dyn DocumentBlobStore>,
        revocation_reserve_enabled: bool,
        quota: Option<Arc<dyn DocumentQuotaStore>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            store,
            blobs,
            standing: None,
            directory: None,
            revocation_reserve_enabled,
            quota,
            deletion_enabled: false,
        })
    }
    // formal: blocked — Forward an ordinary creation without runtime attribution.
    pub async fn create(
        &self,
        caller: &Caller,
        key: &str,
        body: CreateDocument,
    ) -> Result<DocumentView, DocumentError> {
        self.create_guarded(caller, key, body, None).await
    }
    // formal: blocked — Resolve a creation replay before uploading the source and recheck runtime authority before insertion.
    pub(super) async fn create_guarded(
        &self,
        caller: &Caller,
        key: &str,
        body: CreateDocument,
        guard: Option<&dyn super::runtime::RuntimeGuard>,
    ) -> Result<DocumentView, DocumentError> {
        principal(caller)?;
        self.require_account_available(&caller.subject).await?;
        operation_key(key)?;
        crate::rules::owner_write(
            body.markdown.len(),
            types::valid_title(&body.title)
                && types::valid_markdown(&body.markdown)
                && body
                    .origin_agent_id
                    .as_ref()
                    .is_none_or(|id| types::valid_id(id, "agt_")),
        )?;
        let id = types::identity("doc_", &[caller.subject.as_str(), key]);
        let fingerprint = types::fingerprint(&body)?;
        if self.store.tombstone(&id).await?.is_some() {
            return Err(DocumentError::NotFound);
        }
        if let Some(existing) = self.store.get(&id).await? {
            if let Some(guard) = guard {
                guard.validate(Some(&existing)).await?;
            }
            return creation_replay(caller, existing, &fingerprint);
        }
        let now = crate::now_rfc3339();
        if let Some(guard) = guard {
            guard.validate(None).await?;
        }
        let source = self
            .upload(caller.subject.as_str(), &id, body.markdown.as_bytes())
            .await?;
        let metadata = DocumentView {
            id,
            owner_subject: caller.subject.to_string(),
            title: body.title.clone(),
            revision: 1,
            source_revision: 1,
            sha256: source.source.sha256.clone(),
            size_bytes: source.source.bytes,
            created_at: now.clone(),
            updated_at: now.clone(),
            origin_agent_id: body.origin_agent_id,
            access: DocumentAccess::Owner,
        };
        let record = StoredDocument {
            runtime_author_agent_id: guard.and_then(|_| metadata.origin_agent_id.clone()),
            title_search: metadata.title.to_lowercase(),
            revisions: vec![StoredRevision {
                metadata: DocumentRevision {
                    revision: 1,
                    title: body.title,
                    sha256: metadata.sha256.clone(),
                    size_bytes: metadata.size_bytes,
                    created_at: now,
                    author_subject: caller.subject.to_string(),
                },
                object_key: source.source.object_key(),
            }],
            metadata: metadata.clone(),
            shares: vec![],
            links: vec![],
            comments: vec![],
            receipts: Default::default(),
            creation_fingerprint: fingerprint.clone(),
        };
        if let Some(guard) = guard {
            guard.validate(Some(&record)).await?;
        }
        self.validate_write(&record, false)?;
        if self.store.insert_source(&record, &source).await? {
            return Ok(metadata);
        }
        creation_replay(
            caller,
            self.store
                .get(&record.metadata.id)
                .await?
                .ok_or(DocumentError::Unavailable)?,
            &fingerprint,
        )
    }
    // formal: blocked — Require current authority before returning the metadata view.
    pub async fn read(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
    ) -> Result<DocumentView, DocumentError> {
        let record = self.authorize(caller, id, token, false).await?;
        view(caller, token, &record)
    }
    // formal: blocked — Select the current page from authorized rows and exclude erasing owners.
    pub async fn list(
        &self,
        caller: &Caller,
        query: &DocumentQuery,
    ) -> Result<DocumentPage<DocumentView>, DocumentError> {
        principal(caller)?;
        self.require_account_available(&caller.subject).await?;
        query.validate()?;
        let mut records = self.store.list(caller.subject.as_str(), query).await?;
        if records.len() > query.limit() + 1 {
            return Err(DocumentError::Corrupt);
        }
        let more = records.len() > query.limit();
        records.truncate(query.limit());
        let next = if more {
            records.last().map(|r| r.metadata.id.clone())
        } else {
            None
        };
        let mut items = Vec::new();
        for row in records {
            if self
                .account_erasing(&crate::SubjectId::new(&row.metadata.owner_subject), false)
                .await?
            {
                continue;
            }
            // Inventory metadata and grants come from one atomic majority read.
            // Source retrieval independently checks current policy before delivery.
            match row.view(caller.subject.as_str()) {
                Ok(item) => items.push(item),
                Err(DocumentError::NotFound) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(DocumentPage { items, next })
    }
    // formal: blocked — Read a selected immutable source, validate the bytes and reauthorize before delivery.
    pub async fn source(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        revision: Option<u64>,
    ) -> Result<DocumentSource, DocumentError> {
        let record = self.authorize(caller, id, token, false).await?;
        let revision = revision.unwrap_or(record.metadata.source_revision);
        let source = record
            .revisions
            .iter()
            .find(|r| r.metadata.revision == revision)
            .ok_or(DocumentError::NotFound)?;
        let bytes =
            tokio::time::timeout(Duration::from_secs(15), self.blobs.get(&source.object_key))
                .await
                .map_err(|_| DocumentError::Unavailable)??;
        crate::rules::source_integrity(
            bytes.len(),
            source.metadata.size_bytes,
            digest(&bytes) == source.metadata.sha256,
        )?;
        let markdown = String::from_utf8(bytes).map_err(|_| DocumentError::Corrupt)?;
        // Buffer before this final authorization check. No long-lived signed URL
        // or stream can retain a grant that was revoked during object retrieval.
        self.authorize(caller, id, token, false).await?;
        Ok(DocumentSource {
            id: id.to_owned(),
            revision,
            markdown,
        })
    }
    // formal: blocked — Read ordered revision metadata and confirm access before returning the page.
    pub async fn revisions(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        after: u64,
        limit: u16,
    ) -> Result<DocumentPage<DocumentRevision>, DocumentError> {
        page_limit(limit)?;
        let record = self.authorize(caller, id, token, false).await?;
        let mut items: Vec<_> = record
            .revisions
            .into_iter()
            .filter(|r| r.metadata.revision > after)
            .map(|r| r.metadata)
            .take(usize::from(limit) + 1)
            .collect();
        let more = items.len() > usize::from(limit);
        items.truncate(usize::from(limit));
        let next = if more {
            items.last().map(|r| r.revision.to_string())
        } else {
            None
        };
        self.authorize(caller, id, token, false).await?;
        Ok(DocumentPage { items, next })
    }
    // formal: blocked — Filter and order comments under current document authority.
    pub async fn comments(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        after: Option<&str>,
        limit: u16,
    ) -> Result<DocumentPage<DocumentComment>, DocumentError> {
        page_limit(limit)?;
        if after.is_some_and(|v| !valid_id(v, "dcm_")) {
            return Err(DocumentError::Invalid);
        }
        let record = self.authorize(caller, id, token, false).await?;
        let mut items: Vec<_> = record
            .comments
            .into_iter()
            .filter(|r| after.is_none_or(|a| r.id.as_str() > a))
            .collect();
        items.sort_by(|a, b| a.id.cmp(&b.id));
        let more = items.len() > usize::from(limit);
        items.truncate(usize::from(limit));
        let next = if more {
            items.last().map(|r| r.id.clone())
        } else {
            None
        };
        self.authorize(caller, id, token, false).await?;
        Ok(DocumentPage { items, next })
    }
    // formal: blocked — Return link metadata to the owner without exposing token digests.
    pub async fn links(
        &self,
        caller: &Caller,
        id: &str,
    ) -> Result<Vec<DocumentLink>, DocumentError> {
        Ok(self
            .owner(caller, id)
            .await?
            .links
            .into_iter()
            .map(|l| l.metadata)
            .collect())
    }
    // formal: blocked — Check caller, account, document, access and owner standing before returning the record.
    pub(super) async fn authorize(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        comment: bool,
    ) -> Result<StoredDocument, DocumentError> {
        principal(caller)?;
        self.require_account_available(&caller.subject).await?;
        if !valid_id(id, "doc_") {
            return Err(DocumentError::NotFound);
        }
        let record = self.store.get(id).await?.ok_or(DocumentError::NotFound)?;
        let access = access(caller, token, &record)?;
        if comment {
            crate::rules::may_comment(access)?;
        }
        self.require_account_available(&crate::SubjectId::new(&record.metadata.owner_subject))
            .await?;
        Ok(record)
    }
    // formal: blocked — Require owner authority after current document authorization.
    pub(super) async fn owner(
        &self,
        caller: &Caller,
        id: &str,
    ) -> Result<StoredDocument, DocumentError> {
        let record = self.authorize(caller, id, None, false).await?;
        if record.metadata.owner_subject != caller.subject.as_str() {
            return Err(DocumentError::NotFound);
        }
        Ok(record)
    }
    // formal: blocked — Reserve the source before bounded storage I/O.
    pub(super) async fn upload(
        &self,
        owner: &str,
        id: &str,
        bytes: &[u8],
    ) -> Result<DocumentSourceWrite, DocumentError> {
        let source = DocumentSourceReservation::new(owner, id, bytes);
        source.validate()?;
        let fence = match &self.quota {
            Some(quota) => quota.reserve_source(&source).await?,
            None => None,
        };
        let write = DocumentSourceWrite { source, fence };
        tokio::time::timeout(
            Duration::from_secs(15),
            self.blobs.put_source(&write, bytes.to_vec()),
        )
        .await
        .map_err(|_| DocumentError::Unavailable)??;
        Ok(write)
    }
}
// formal: blocked — Select the live direct and link grants before resolving their precedence.
pub(super) fn access(
    caller: &Caller,
    token: Option<&str>,
    record: &StoredDocument,
) -> Result<DocumentAccess, DocumentError> {
    if record.metadata.owner_subject == caller.subject.as_str() {
        return crate::rules::access(true, None, None);
    }
    let direct = record
        .shares
        .iter()
        .find(|s| s.subject == caller.subject.as_str())
        .map(|s| s.permission);
    let linked = token
        .filter(|t| valid_token(t))
        .and_then(|t| {
            record
                .links
                .iter()
                .find(|l| l.token_sha256 == digest(t.as_bytes()))
        })
        .map(|l| l.metadata.permission);
    crate::rules::access(false, direct, linked)
}
// formal: blocked — Attach the current authority to the returned metadata.
pub(super) fn view(
    caller: &Caller,
    token: Option<&str>,
    record: &StoredDocument,
) -> Result<DocumentView, DocumentError> {
    let mut view = record.metadata.clone();
    view.access = access(caller, token, record)?;
    Ok(view)
}
// formal: core — Supply the subject check and sandbox capability decision. | rules::principal
pub(super) fn principal(caller: &Caller) -> Result<(), DocumentError> {
    crate::rules::principal(
        types::valid_subject(caller.subject.as_str()),
        caller.require(Capability::UseOwnSandboxes).is_ok(),
    )
}
// formal: core — Supply the byte length and printable ASCII observation. | rules::operation_key
pub(super) fn operation_key(key: &str) -> Result<(), DocumentError> {
    crate::rules::operation_key(
        key.len(),
        key.len() <= 255 && key.bytes().all(|b| (0x21..=0x7e).contains(&b)),
    )
}
// formal: core — Apply the digest spelling to the token. | rules::lower_hex
pub(super) fn valid_token(value: &str) -> bool {
    valid_digest(value)
}
// formal: no decision — Format the owner, document and digest in storage order.
pub(super) fn object_key(owner: &str, id: &str, sha: &str) -> String {
    format!("documents/{}/{id}/{sha}.md", digest(owner.as_bytes()))
}
// formal: core — Apply the document page limit to the supplied value. | rules::page_limit
fn page_limit(limit: u16) -> Result<(), DocumentError> {
    crate::rules::page_limit(limit)
}
// formal: core — Return the original view only for the exact owner and fingerprint. | rules::replay
fn creation_replay(
    caller: &Caller,
    record: StoredDocument,
    fingerprint: &str,
) -> Result<DocumentView, DocumentError> {
    crate::rules::replay(
        record.metadata.owner_subject == caller.subject.as_str(),
        record.creation_fingerprint == fingerprint,
    )?;
    Ok(record.metadata)
}
