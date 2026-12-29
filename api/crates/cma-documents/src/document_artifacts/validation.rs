use super::*;
impl StoredDocument {
    // formal: blocked — String::to_lowercase and cma_types::seconds_from_rfc3339 supply title and timestamp facts, SHA-256 supplies expected keys and Serde supplies the byte count. stored_origin, latest_source, stored_entry, grant_set, unique_ids and comment_history cover the corresponding data. Full aggregate sequencing remains open.
    pub fn validate(&self) -> Result<(), DocumentError> {
        let m = &self.metadata;
        if !crate::rules::stored_origin(
            self.runtime_author_agent_id.as_deref(),
            m.origin_agent_id.as_deref(),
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
        if !crate::rules::latest_source(m, &last.metadata) {
            return Err(DocumentError::Corrupt);
        }
        let mut prior = 0;
        for r in &self.revisions {
            let key = service::object_key(&m.owner_subject, &m.id, &r.metadata.sha256);
            if !crate::rules::stored_entry(r, prior, m.revision, &key) {
                return Err(DocumentError::Corrupt);
            }
            prior = r.metadata.revision;
        }
        if !crate::rules::grant_set(&self.shares, &m.owner_subject) {
            return Err(DocumentError::Corrupt);
        }
        let mut ids = Vec::with_capacity(self.links.len());
        for link in &self.links {
            if !valid_id(&link.metadata.id, "dln_") || !service::valid_token(&link.token_sha256) {
                return Err(DocumentError::Corrupt);
            }
            ids.push(link.metadata.id.as_str());
        }
        if !crate::rules::unique_ids(&ids) {
            return Err(DocumentError::Corrupt);
        }
        ids.clear();
        for comment in &self.comments {
            if !valid_id(&comment.id, "dcm_")
                || !types::valid_subject(&comment.author_subject)
                || !crate::rules::checked_comment(&comment.body)
            {
                return Err(DocumentError::Corrupt);
            }
            ids.push(comment.id.as_str());
        }
        if !crate::rules::unique_ids(&ids) {
            return Err(DocumentError::Corrupt);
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

    // formal: blocked — serde_json::to_vec supplies the stored payload length or a serialization failure.
    pub(super) fn metadata_bytes(&self) -> Result<usize, DocumentError> {
        serde_json::to_vec(self)
            .map(|bytes| bytes.len())
            .map_err(|_| DocumentError::Corrupt)
    }
}

impl DocumentService {
    // formal: blocked — metadata_bytes calls serde_json::to_vec when write_budget requires measurement. write_fits checks the resulting byte count. The adapter supplies the same aggregate to the compatible reader.
    pub(super) fn validate_write(
        &self,
        record: &StoredDocument,
        revocation: bool,
    ) -> Result<(), DocumentError> {
        // Reader compatibility must never implicitly activate expanded writes.
        let receipts = record.receipts.len();
        if crate::rules::write_budget(self.revocation_reserve_enabled, revocation, receipts)?
            && !crate::rules::write_fits(
                self.revocation_reserve_enabled,
                revocation,
                receipts,
                record.metadata_bytes()?,
            )
        {
            return Err(DocumentError::Capacity);
        }
        record.validate()
    }
}
