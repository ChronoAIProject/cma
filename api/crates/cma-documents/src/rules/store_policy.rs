use super::{DocumentError, DocumentView};
use crate::document_artifacts::DocumentSourceWrite;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("store_policy_spec.rs");

/// Rule — A fenced source always uses transactional publication, even with the rollout flag off.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures uses_source_transaction_result(enabled, write, result)))]
pub fn uses_source_transaction(enabled: bool, write: &DocumentSourceWrite) -> bool {
    enabled || write.fence.is_some()
}

/// Rule — A delete requires the transactional source-commit path to be enabled.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures require_delete_transaction_result(enabled, result)))]
pub fn require_delete_transaction(enabled: bool) -> Result<(), DocumentError> {
    if enabled {
        Ok(())
    } else {
        Err(DocumentError::Unavailable)
    }
}

/// Rule — A deletion audit must identify the original document, owner and live revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deletion_audit_identity_result(audit, audit_owner_hash, deleted_id, deleted_owner_hash, expected_revision, result)))]
pub fn deletion_audit_identity(
    audit: &DocumentView,
    audit_owner_hash: &str,
    deleted_id: &str,
    deleted_owner_hash: &str,
    expected_revision: u64,
) -> Result<(), DocumentError> {
    if audit.id.as_str() == deleted_id
        && audit_owner_hash == deleted_owner_hash
        && audit.revision == expected_revision
    {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}
