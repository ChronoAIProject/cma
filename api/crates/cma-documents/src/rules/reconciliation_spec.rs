verus! {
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
