verus! {

pub open spec fn claim_inventory_list_allowed_rule(zero_list: bool, allowed: bool) -> bool {
    allowed <==> !zero_list
}

pub open spec fn claim_inventory_label_rule(observed: Option<&str>, deployment: &str, result: bool) -> bool {
    result <==> observed.is_some() && observed.unwrap()@ == deployment@
}

pub open spec fn claim_inventory_annotation_rule(bytes: usize, result: bool) -> bool {
    result <==> bytes <= 131_072
}

pub open spec fn inventory_snapshot_version_rule(
    previous: Option<&str>, observed: Option<&str>, result: Result<&str, InventoryPageError>,
) -> bool {
    if observed.is_none() || observed.unwrap()@.len() == 0 {
        result == Err(InventoryPageError::MissingVersion)
    } else if previous.is_some() && previous.unwrap()@ != observed.unwrap()@ {
        result == Err(InventoryPageError::VersionChanged)
    } else {
        result == Ok(observed.unwrap())
    }
}

pub open spec fn inventory_identity_rule(
    observed: Option<&str>, result: Result<&str, InventoryPageError>,
) -> bool {
    if observed.is_some() && observed.unwrap()@.len() > 0 {
        result == Ok(observed.unwrap())
    } else {
        result == Err(InventoryPageError::MissingIdentity)
    }
}

pub open spec fn inventory_registered_identity_rule(
    inserted: bool, count: usize, result: Result<(), InventoryPageError>,
) -> bool {
    &&& (result == Err(InventoryPageError::RepeatedIdentity) <==> !inserted)
    &&& (result == Err(InventoryPageError::IdentityLimit) <==> inserted && count > 10_000)
    &&& (result == Ok(()) <==> inserted && count <= 10_000)
}

pub open spec fn inventory_continuation_rule(cursor: Option<&str>, result: Option<&str>) -> bool {
    result == if cursor.is_some() && cursor.unwrap()@.len() > 0 { cursor } else { None }
}

pub open spec fn inventory_token_length_rule(length: usize, result: bool) -> bool {
    result <==> length <= 16_384
}

pub open spec fn inventory_next_page_rule(
    inserted: bool, pages: usize, result: Result<(), InventoryPageError>,
) -> bool {
    &&& (result == Err(InventoryPageError::ContinuationDidNotAdvance) <==> !inserted)
    &&& (result == Err(InventoryPageError::PageLimit) <==> inserted && pages >= 100)
    &&& (result == Ok(()) <==> inserted && pages < 100)
}

}
