verus! {
pub open spec fn deletion_obligation_fields_result(
    prior: TombstoneSnapshot,
    activation: DeletionActivation,
    result: Result<DeletionObligationFields, DocumentError>,
) -> bool {
    let ready = super::checked_activation_result(
        activation.version,
        activation.kind,
        activation.phase,
        activation.inventory_sha256,
        activation.activation_id,
        activation.baseline_rows,
        activation.next_row,
        true,
    );
    match result {
        Ok(fields) => ready
            && fields.version == 1
            && fields.kind@ == "deletion"@
            && fields.owner_hash@ == prior.owner_hash@
            && fields.document_id@ == prior.id@
            && fields.request_hash@ == prior.request_hash@
            && fields.revision == prior.deleted_revision
            && fields.deleted_at@ == prior.deleted_at@
            && fields.activation_id@ == activation.activation_id->Some_0@
            && fields.inventory_sha256@ == activation.inventory_sha256->Some_0@,
        Err(error) => !ready && error == DocumentError::Unavailable,
    }
}

pub open spec fn deletion_owner_lookup_result<T>(
    found: Result<T, DocumentError>,
    result: Result<Option<T>, DocumentError>,
) -> bool {
    result == match found {
        Ok(record) => Ok(Some(record)),
        Err(DocumentError::NotFound) => Ok(None),
        Err(error) => Err(error),
    }
}

pub open spec fn deletion_owner_readback_result<T>(
    found: Result<Option<T>, DocumentError>,
    result: Result<T, DocumentError>,
) -> bool {
    result == match found {
        Ok(Some(tombstone)) => Ok(tombstone),
        Ok(None) => Err(DocumentError::NotFound),
        Err(error) => Err(error),
    }
}

pub open spec fn tombstone_snapshot_result(
    prior: TombstoneSnapshot,
    observed: Option<TombstoneSnapshot>,
    result: Result<DeletionMarkerCheck, DocumentError>,
) -> bool {
    let same_record = observed matches Some(row)
        && row.id@ == prior.id@
        && row.owner_hash@ == prior.owner_hash@
        && row.expected_revision == prior.expected_revision
        && row.deleted_revision == prior.deleted_revision
        && row.deleted_at@ == prior.deleted_at@;
    let exact = same_record && observed->Some_0.request_hash@ == prior.request_hash@;
    &&& (result is Ok) ==> (same_record && observed->Some_0.request_hash@ == prior.request_hash@)
    &&& exact ==> (result is Ok)
    &&& !(result is Ok) ==> (result == Err(DocumentError::Unavailable))
}

pub open spec fn confirm_deletion_marker_result(exact: bool, result: Result<bool, DocumentError>) -> bool {
    &&& (result == Ok(true)) == exact
    &&& (result == Err(DocumentError::Unavailable)) == !exact
}
}
