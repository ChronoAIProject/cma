use super::*;
impl StoredDocument {
    // formal: blocked — Serde JSON measures the metadata after field validation. reader_priority propagates the first field refusal before an oversized envelope.
    pub fn validate(&self) -> Result<(), DocumentError> {
        let checked = self.validate_fields();
        let measured = if checked.is_ok() {
            self.metadata_bytes()
        } else {
            Ok(0)
        };
        crate::rules::reader_priority(checked, measured, self.shares.len(), self.links.len())
    }

    // formal: blocked — RFC3339 parsing, Unicode lowercase, SHA-256 key generation and BTreeMap::len supply observations. stored_owner_title requires owner access and the actual normalized title. stored_history, grant_set, stored_links and stored_comments check the original collections.
    fn validate_fields(&self) -> Result<(), DocumentError> {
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
            || !crate::rules::stored_owner_title(m, &self.title_search, &m.title.to_lowercase())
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
        let keys: Vec<_> = self
            .revisions
            .iter()
            .map(|row| service::object_key(&m.owner_subject, &m.id, &row.metadata.sha256))
            .collect();
        if !crate::rules::stored_history(m, &self.revisions, &keys)
            || !crate::rules::grant_set(&self.shares, &m.owner_subject)
            || !crate::rules::stored_links(&self.links)
            || !crate::rules::stored_comments(&self.comments, &self.revisions)
        {
            return Err(DocumentError::Corrupt);
        }
        // Each removed grant/link releases enough space for its revoke receipt.
        // The absolute ceiling remains below 13 MiB, including all reserves.
        Ok(())
    }

    // formal: core — Require a successful serialization and measure the bytes it produced. | rules::required_stored_value
    pub(super) fn metadata_bytes(&self) -> Result<usize, DocumentError> {
        let bytes = crate::rules::required_stored_value(serde_json::to_vec(self).ok())?;
        Ok(bytes.len())
    }
}

impl DocumentService {
    // formal: blocked — Serde JSON measures the payload when write_budget requires it. write_priority enforces count, serialization, byte limit and aggregate validation in that order, including revocations.
    pub(super) fn validate_write(
        &self,
        record: &StoredDocument,
        revocation: bool,
    ) -> Result<(), DocumentError> {
        // Reader compatibility must never implicitly activate expanded writes.
        let receipts = record.receipts.len();
        let enabled = self.revocation_reserve_enabled;
        let measured = if crate::rules::write_budget(enabled, revocation, receipts)? {
            record.metadata_bytes()
        } else {
            Ok(0)
        };
        let aggregate = if measured
            .as_ref()
            .is_ok_and(|bytes| crate::rules::write_fits(enabled, revocation, receipts, *bytes))
        {
            record.validate()
        } else {
            Ok(())
        };
        crate::rules::write_priority(enabled, revocation, receipts, measured, aggregate)
    }
}
