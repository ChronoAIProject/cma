use super::*;
use std::collections::BTreeSet;
impl StoredDocument {
    // formal: blocked — Check the aggregate, ordered history, unique policy entries and revocation allowance.
    pub fn validate(&self) -> Result<(), DocumentError> {
        let m = &self.metadata;
        if !crate::rules::valid_origin(
            self.runtime_author_agent_id
                .as_ref()
                .map(|id| (valid_id(id, "agt_"), m.origin_agent_id.as_ref() == Some(id))),
        ) {
            return Err(DocumentError::Corrupt);
        }
        if !valid_id(&m.id, "doc_")
            || !types::valid_subject(&m.owner_subject)
            || !types::valid_title(&m.title)
            || self.title_search != m.title.to_lowercase()
            || m.access != DocumentAccess::Owner
            || !crate::rules::stored_counts(
                m.revision,
                m.source_revision,
                self.revisions.len(),
                self.shares.len(),
                self.links.len(),
                self.comments.len(),
                self.receipts.len(),
            )
            || crate::seconds_from_rfc3339(&m.created_at).is_none()
            || crate::seconds_from_rfc3339(&m.updated_at).is_none()
        {
            return Err(DocumentError::Corrupt);
        }
        let last = self.revisions.last().ok_or(DocumentError::Corrupt)?;
        if !crate::rules::last_revision(
            m.source_revision,
            last.metadata.revision,
            last.metadata.title == m.title,
            last.metadata.sha256 == m.sha256,
            last.metadata.size_bytes == m.size_bytes,
        ) {
            return Err(DocumentError::Corrupt);
        }
        let mut prior = 0;
        for r in &self.revisions {
            let s = &r.metadata;
            if !crate::rules::ordered_revision(prior, s.revision, m.revision)
                || !service::valid_token(&s.sha256)
                || !crate::rules::valid_source(
                    usize::try_from(s.size_bytes).unwrap_or(usize::MAX),
                    false,
                )
                || !types::valid_title(&s.title)
                || !types::valid_subject(&s.author_subject)
                || r.object_key != service::object_key(&m.owner_subject, &m.id, &s.sha256)
            {
                return Err(DocumentError::Corrupt);
            }
            prior = s.revision;
        }
        let mut ids = BTreeSet::new();
        for share in &self.shares {
            if !types::valid_subject(&share.subject)
                || share.subject == m.owner_subject
                || !ids.insert(&share.subject)
            {
                return Err(DocumentError::Corrupt);
            }
        }
        let mut ids = BTreeSet::new();
        for link in &self.links {
            if !valid_id(&link.metadata.id, "dln_")
                || !service::valid_token(&link.token_sha256)
                || !ids.insert(&link.metadata.id)
            {
                return Err(DocumentError::Corrupt);
            }
        }
        let mut ids = BTreeSet::new();
        for comment in &self.comments {
            if !valid_id(&comment.id, "dcm_")
                || !ids.insert(&comment.id)
                || !types::valid_subject(&comment.author_subject)
                || !crate::rules::valid_comment(
                    comment.body.len(),
                    !comment.body.trim().is_empty(),
                    comment.body.contains('\0'),
                )
            {
                return Err(DocumentError::Corrupt);
            }
        }
        let comment_revisions: Vec<_> = self
            .comments
            .iter()
            .map(|comment| comment.document_revision)
            .collect();
        if !crate::rules::comment_history(&self.revisions, &comment_revisions) {
            return Err(DocumentError::Corrupt);
        }
        // Each removed grant/link releases enough space for its revoke receipt.
        // The absolute ceiling remains below 13 MiB, including all reserves.
        if !crate::rules::metadata_fits(self.shares.len(), self.links.len(), self.metadata_bytes()?)
        {
            return Err(DocumentError::Capacity);
        }
        Ok(())
    }

    // formal: blocked — Reject failed serialization before measuring the stored aggregate.
    pub(super) fn metadata_bytes(&self) -> Result<usize, DocumentError> {
        serde_json::to_vec(self)
            .map(|bytes| bytes.len())
            .map_err(|_| DocumentError::Corrupt)
    }
}

impl DocumentService {
    // formal: blocked — Check ordinary write limits before the compatible reader envelope.
    pub(super) fn validate_write(
        &self,
        record: &StoredDocument,
        revocation: bool,
    ) -> Result<(), DocumentError> {
        // Reader compatibility must never implicitly activate expanded writes.
        let receipts = record.receipts.len();
        let reserve = self.revocation_reserve_enabled && revocation;
        if !reserve
            && (receipts > MAX_RECEIPTS
                || !crate::rules::write_fits(
                    self.revocation_reserve_enabled,
                    revocation,
                    receipts,
                    record.metadata_bytes()?,
                ))
        {
            return Err(DocumentError::Capacity);
        }
        record.validate()
    }
}
