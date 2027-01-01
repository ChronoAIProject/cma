verus! {

pub open spec fn pool_inventory_identity_rule(
    name_inserted: bool,
    uid_inserted: Option<bool>,
    count: usize,
    result: Result<(), InventoryPageError>,
) -> bool {
    result == if !name_inserted || uid_inserted != Some(true) {
        Err(InventoryPageError::RepeatedIdentity)
    } else if count > 10_000 {
        Err(InventoryPageError::IdentityLimit)
    } else {
        Ok(())
    }
}

pub open spec fn pool_inventory_page_rule(
    cursor_bytes: usize,
    inserted: Option<bool>,
    page_number: usize,
    result: Result<(), InventoryPageError>,
) -> bool {
    result == if inserted != Some(true) || cursor_bytes > 16_384 {
        Err(InventoryPageError::ContinuationDidNotAdvance)
    } else if page_number >= 100 {
        Err(InventoryPageError::PageLimit)
    } else {
        Ok(())
    }
}

pub open spec fn pool_inventory_source_rule<C>(
    cache: Option<C>, zero_list: bool, result: PoolInventorySource<C>,
) -> bool {
    if let Some(cache) = cache {
        result == PoolInventorySource::Cached(cache)
    } else if zero_list {
        result == PoolInventorySource::WaitForCache
    } else {
        result == PoolInventorySource::List
    }
}

pub open spec fn pool_inventory_read_definition_rule(deleting: bool, result: bool) -> bool {
    result != deleting
}

pub open spec fn pool_inventory_row_rule<S, E, P>(
    observed: Result<Result<S, E>, P>,
    result: Result<PoolInventoryRow<S, E>, P>,
) -> bool {
    match observed {
        Ok(Ok(status)) => result == Ok(PoolInventoryRow::Include(status)),
        Ok(Err(error)) => result == Ok(PoolInventoryRow::Skip(error)),
        Err(error) => result == Err(error),
    }
}

pub open spec fn pool_inventory_prepared_rule<T, S, E>(
    prepared: Result<T, E>,
    result: Result<T, PoolInventoryRow<S, E>>,
) -> bool {
    match prepared {
        Ok(definition) => result == Ok(definition),
        Err(error) => result == Err(PoolInventoryRow::Invalid(error)),
    }
}

}
