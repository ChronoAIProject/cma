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
    // formal: no decision — Forward creation with no runtime guard.
    pub async fn create(
        &self,
        caller: &Caller,
        key: &str,
        body: CreateDocument,
    ) -> Result<DocumentView, DocumentError> {
        self.create_guarded(caller, key, body, None).await
    }
    // formal: blocked — DocumentStore::tombstone, get and insert_source determine fresh creation versus replay. RuntimeGuard::validate and upload are separate effects. creation_response checks the exact stored outcome and owner_write controls oversize refusal.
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
    // formal: no decision — Pass the result of authorize to view and return that result.
    pub async fn read(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
    ) -> Result<DocumentView, DocumentError> {
        let record = self.authorize(caller, id, token, false).await?;
        view(caller, token, &record)
    }
    // formal: blocked — DocumentStore::list supplies raw order and DocumentAccountStanding::erasing supplies visibility. listing_page binds the cursor and the retained prefix to the raw document rows before filtering. listed_owner_visibility consumes the observed erasure result, and ordered_results preserves visible order.
    pub async fn list(
        &self,
        caller: &Caller,
        query: &DocumentQuery,
    ) -> Result<DocumentPage<DocumentView>, DocumentError> {
        principal(caller)?;
        self.require_account_available(&caller.subject).await?;
        query.validate()?;
        let records = self.store.list(caller.subject.as_str(), query).await?;
        let (records, next) = listing_page(records, query.limit())?;
        let mut observed = Vec::with_capacity(records.len());
        for row in records {
            let erasing = self
                .account_erasing(&crate::SubjectId::new(&row.metadata.owner_subject), false)
                .await?;
            // Inventory metadata and grants come from one atomic majority read.
            // Source retrieval independently checks current policy before delivery.
            observed.push(listed_owner_visibility(
                row,
                caller.subject.as_str(),
                erasing,
            )?);
        }
        let items = crate::rules::ordered_results(observed);
        Ok(DocumentPage { items, next })
    }
    // formal: blocked — DocumentBlobStore::get runs under tokio::time::timeout, String::from_utf8 decodes the actual bytes and authorize rechecks the live grant. source_entry, source_integrity and release cover the resulting decisions.
    pub async fn source(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        revision: Option<u64>,
    ) -> Result<DocumentSource, DocumentError> {
        let record = self.authorize(caller, id, token, false).await?;
        let source = crate::rules::source_entry(
            &record.revisions,
            revision,
            record.metadata.source_revision,
        )?;
        let revision = source.metadata.revision;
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
        let confirmed = self.authorize(caller, id, token, false).await;
        crate::rules::release(
            DocumentSource {
                id: id.to_owned(),
                revision,
                markdown,
            },
            confirmed.map(|_| ()),
        )
    }
    // formal: blocked — DocumentStore::get supplies the authorized record through authorize, and u64::to_string encodes the cursor. page_window proves the retained prefix and continuation. The ordered revision selection and recheck sequence remain open.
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
        let items: Vec<_> = record
            .revisions
            .into_iter()
            .filter(|r| r.metadata.revision > after)
            .map(|r| r.metadata)
            .take(usize::from(limit) + 1)
            .collect();
        let (items, more) = crate::rules::page_window(items, usize::from(limit));
        let next = if more {
            items.last().map(|r| r.revision.to_string())
        } else {
            None
        };
        self.authorize(caller, id, token, false).await?;
        Ok(DocumentPage { items, next })
    }
    // formal: blocked — DocumentStore::get supplies the authorized record through authorize. Vec::sort_by fixes stored comment ordering. page_window proves the retained prefix and continuation. Filtering and final authorization remain open.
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
        let (items, more) = crate::rules::page_window(items, usize::from(limit));
        let next = if more {
            items.last().map(|r| r.id.clone())
        } else {
            None
        };
        self.authorize(caller, id, token, false).await?;
        Ok(DocumentPage { items, next })
    }
    // formal: no decision — Project link metadata from the authorized owner record.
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
    // formal: blocked — DocumentAccountStanding and DocumentStore::get provide caller status, record presence and owner status in order. caller_gate and record_admission bind the actual ID, owner, caller, shares, links and comment right.
    pub(super) async fn authorize(
        &self,
        caller: &Caller,
        id: &str,
        token: Option<&str>,
        comment: bool,
    ) -> Result<StoredDocument, DocumentError> {
        let principal = principal(caller);
        let standing = if principal.is_ok() {
            self.require_account_available(&caller.subject).await
        } else {
            Ok(())
        };
        crate::rules::caller_gate(principal, standing, id)?;
        let record = self.store.get(id).await?.ok_or(DocumentError::NotFound)?;
        let subject = caller.subject.as_str();
        let digest = presented_digest(&record.metadata.owner_subject, subject, token);
        crate::rules::record_admission(
            &record.metadata,
            &record.shares,
            &record.links,
            subject,
            digest.as_deref(),
            comment,
        )?;
        self.require_account_available(&crate::SubjectId::new(&record.metadata.owner_subject))
            .await?;
        Ok(record)
    }
    // formal: blocked — The authorize future determines availability and visible policy. require_owner checks the exact owner of its returned record.
    pub(super) async fn owner(
        &self,
        caller: &Caller,
        id: &str,
    ) -> Result<StoredDocument, DocumentError> {
        let record = self.authorize(caller, id, None, false).await?;
        crate::rules::require_owner(&record.metadata.owner_subject, caller.subject.as_str())?;
        Ok(record)
    }
    // formal: blocked — DocumentQuotaStore::reserve_source supplies the fence and DocumentBlobStore::put_source runs under tokio::time::timeout. checked_source validates the reservation before either call.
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
// formal: blocked — SHA-256 hashes the original token selected by token_input.
fn presented_digest(owner: &str, subject: &str, token: Option<&str>) -> Option<String> {
    crate::rules::token_input(owner, subject, token).map(|token| digest(token.as_bytes()))
}
// formal: blocked — presented_digest invokes SHA-256 after token_input. current_access binds ownership, grants and links to the resulting digest.
pub(super) fn access(
    caller: &Caller,
    token: Option<&str>,
    record: &StoredDocument,
) -> Result<DocumentAccess, DocumentError> {
    let subject = caller.subject.as_str();
    let digest = presented_digest(&record.metadata.owner_subject, subject, token);
    crate::rules::current_access(
        &record.metadata.owner_subject,
        subject,
        &record.shares,
        &record.links,
        digest.as_deref(),
    )
}
// formal: core — Project current access into the cloned view. | rules::project_view
pub(super) fn view(
    caller: &Caller,
    token: Option<&str>,
    record: &StoredDocument,
) -> Result<DocumentView, DocumentError> {
    crate::rules::project_view(record.metadata.clone(), access(caller, token, record))
}
// formal: core — Bind the subject and capability lookup. | rules::document_principal
pub(super) fn principal(caller: &Caller) -> Result<(), DocumentError> {
    crate::rules::document_principal(caller.subject.as_str(), |requirement| match requirement {
        crate::rules::DocumentCapability::UseOwnSandboxes => {
            caller.require(Capability::UseOwnSandboxes).is_ok()
        }
    })
}
// formal: core — Supply the byte length and printable ASCII observation. | rules::operation_key_bytes
pub(super) fn operation_key(key: &str) -> Result<(), DocumentError> {
    crate::rules::operation_key_bytes(key.as_bytes())
}
// formal: core — Apply the digest spelling to the token. | rules::digest_bytes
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
// formal: core — Return the original view only for the exact owner and fingerprint. | rules::creation_response
fn creation_replay(
    caller: &Caller,
    record: StoredDocument,
    fingerprint: &str,
) -> Result<DocumentView, DocumentError> {
    crate::rules::creation_response(
        record.metadata,
        caller.subject.as_str(),
        &record.creation_fingerprint,
        fingerprint,
    )
}
