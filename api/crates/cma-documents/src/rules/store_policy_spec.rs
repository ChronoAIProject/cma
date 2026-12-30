verus! {
pub open spec fn uses_source_transaction_result(enabled: bool, write: &DocumentSourceWrite, result: bool) -> bool {
    result == (enabled || write.fence is Some)
}

pub open spec fn require_delete_transaction_result(enabled: bool, result: Result<(), DocumentError>) -> bool {
    result == if enabled { Ok(()) } else { Err(DocumentError::Unavailable) }
}

pub open spec fn deletion_audit_identity_result(
    audit: &DocumentView,
    audit_owner_hash: &str,
    deleted_id: &str,
    deleted_owner_hash: &str,
    expected_revision: u64,
    result: Result<(), DocumentError>,
) -> bool {
    let identity = audit.id@ == deleted_id@ && audit_owner_hash@ == deleted_owner_hash@;
    let revision = audit.revision == expected_revision;
    result == if identity && revision { Ok(()) } else { Err(DocumentError::Corrupt) }
}
}
