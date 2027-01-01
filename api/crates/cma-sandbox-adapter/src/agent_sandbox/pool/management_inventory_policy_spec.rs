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

}
