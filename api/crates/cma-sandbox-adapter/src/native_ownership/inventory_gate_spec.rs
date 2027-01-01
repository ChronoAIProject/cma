use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn inventory_claim_record_rule(
    owner: Option<&str>,
    deployment: &str,
    annotation: Option<&str>,
    result: InventoryClaimRecord<'_>,
) -> bool {
    let owned = owner.is_some() && owner->Some_0@ == deployment@;
    let bounded = annotation.is_some() && annotation->Some_0.spec_bytes().len() <= 131_072;
    match result {
        InventoryClaimRecord::Foreign => !owned,
        InventoryClaimRecord::Missing => owned && !bounded,
        InventoryClaimRecord::Decode(record) => owned && bounded && annotation == Some(record),
    }
}

pub open spec fn inventory_page_version_rule(
    retained: Option<&str>,
    observed: Option<&str>,
    result: Result<&str, InventoryPageRefusal>,
) -> bool {
    let usable = observed.is_some() && observed->Some_0@.len() > 0;
    let consistent = retained.is_none() || (observed.is_some() && retained->Some_0@ == observed->Some_0@);
    match result {
        Ok(version) => usable && observed == Some(version) && consistent,
        Err(InventoryPageRefusal::MissingVersion) => !usable,
        Err(InventoryPageRefusal::ChangedVersion) => usable && !consistent,
        _ => false,
    }
}

pub open spec fn inventory_page_token_rule(
    observed: Option<&str>,
    result: Result<Option<&str>, InventoryPageRefusal>,
) -> bool {
    let bytes = if observed.is_some() { observed->Some_0.spec_bytes().len() } else { 0 };
    match result {
        Ok(None) => bytes == 0,
        Ok(Some(token)) => 0 < bytes <= 16_384 && observed == Some(token),
        Err(InventoryPageRefusal::DidNotAdvance) => bytes > 16_384,
        _ => false,
    }
}

pub open spec fn inventory_page_progress_rule(
    retained: Seq<String>,
    observed: &str,
    pages: usize,
    result: Result<(), InventoryPageRefusal>,
) -> bool {
    let repeated = exists |i: int| 0 <= i < retained.len()
        && (#[trigger] retained[i])@ == observed@;
    match result {
        Ok(()) => !repeated && pages < 100,
        Err(InventoryPageRefusal::DidNotAdvance) => repeated,
        Err(InventoryPageRefusal::PageBound) => !repeated && pages >= 100,
        _ => false,
    }
}

pub open spec fn inventory_identity_count_rule(count: usize, allowed: bool) -> bool {
    allowed == (count <= 10_000)
}

}
