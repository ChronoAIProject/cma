verus! {
pub open spec fn acquisition_backoff_update_rule<T, A>(
    result: &Result<Option<A>, OwnershipError>,
    before: Option<T>,
    update: AcquisitionBackoffUpdate<T>,
) -> bool {
    let stale = (*result) matches Err(error) && error is Stale;
    let granted = (*result) matches Ok(authority) && authority is Some;
    match update {
        AcquisitionBackoffUpdate::Clear => granted,
        AcquisitionBackoffUpdate::RecordObserved(work) => stale && before == Some(work),
        AcquisitionBackoffUpdate::ReadAfterStale => stale && before is None,
        AcquisitionBackoffUpdate::Keep => !stale && !granted,
    }
}
}
