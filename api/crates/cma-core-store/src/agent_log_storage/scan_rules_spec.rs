verus! {

pub open spec fn legacy_scan_batch_row<T, E>(
    item: Result<Option<T>, E>, row: Result<T, BatchRefusal<E>>,
) -> bool {
    match item {
        Ok(Some(document)) => row == Ok::<T, BatchRefusal<E>>(document),
        Ok(None) => row matches Err(refusal) && refusal is NotADocument,
        Err(error) => row matches Err(refusal) && refusal == BatchRefusal::Undecodable(error),
    }
}

}
