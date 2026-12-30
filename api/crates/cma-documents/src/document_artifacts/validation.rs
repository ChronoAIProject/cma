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

    // formal: blocked — RFC3339 parsing, Unicode lowercase, SHA-256 key generation and BTreeMap::len supply observations. stored_document_metadata combines owner access, the actual normalized title, shape and timestamp checks. stored_document_collections requires all collection checks. stored_history, grant_set, stored_links and stored_comments check the original collections.
    fn validate_fields(&self) -> Result<(), DocumentError> {
        let m = &self.metadata;
        crate::rules::stored_document_metadata(
            m,
            &self.title_search,
            &m.title.to_lowercase(),
            self.runtime_author_agent_id.as_deref(),
            crate::rules::StoredDocumentCollections {
                history: &self.revisions,
                grants: &self.shares,
                links: &self.links,
                comments: &self.comments,
                receipts: self.receipts.len(),
            },
            (
                crate::seconds_from_rfc3339(&m.created_at),
                crate::seconds_from_rfc3339(&m.updated_at),
            ),
        )?;
        let keys: Vec<_> = self
            .revisions
            .iter()
            .map(|row| service::object_key(&m.owner_subject, &m.id, &row.metadata.sha256))
            .collect();
        crate::rules::stored_document_collections(
            m,
            &self.revisions,
            &keys,
            &self.shares,
            &self.links,
            &self.comments,
        )?;
        // Each removed grant/link releases enough space for its revoke receipt.
        // The absolute ceiling remains below 13 MiB, including all reserves.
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
