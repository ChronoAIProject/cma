use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn inventory_limit_rule(limit: usize, accepted: bool) -> bool {
    accepted <==> 1 <= limit <= 32
}

pub open spec fn inventory_header_valid(index: InventoryIndex<'_>, issuer: &str) -> bool {
    &&& index.version == Some(1)
    &&& (index.issuer matches Some(stored) && stored.spec_bytes() == issuer.spec_bytes())
    &&& (index.registered matches Some(count) && count >= 0 && index.unresolved == Some(count))
}

pub open spec fn inventory_resume_rule(
    index: InventoryIndex<'_>,
    issuer: &str,
    result: Result<Option<(&str, i64)>, EvidenceError>,
) -> bool {
    match result {
        Ok(None) => inventory_header_valid(index, issuer) && index.complete == Some(true),
        Ok(Some((after, count))) => {
            &&& inventory_header_valid(index, issuer)
            &&& index.complete == Some(false)
            &&& index.after == Some(after)
            &&& index.registered == Some(count)
        },
        Err(error) => {
            &&& error is Corrupt
            &&& (!inventory_header_valid(index, issuer)
                || index.complete is None
                || (index.complete == Some(false) && index.after is None))
        },
    }
}

pub open spec fn inventory_advance_rule(
    registered: i64, stream_retained: bool, result: Result<i64, EvidenceError>,
) -> bool {
    match result {
        Ok(count) => stream_retained && count as int == registered as int + 1,
        Err(error) => error is Corrupt && (!stream_retained || registered == i64::MAX),
    }
}

}
