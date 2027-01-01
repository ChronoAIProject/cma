verus! {

pub open spec fn usage_snapshot_error_rule(
    continuation: bool,
    command_code: Option<i32>,
    failure: SnapshotReadFailure,
) -> bool {
    (failure is InvalidContinuation) <==> continuation && command_code == Some(239)
}

pub open spec fn usage_recheck_rule(rows: usize, recheck: bool) -> bool {
    recheck <==> rows > 0
}

pub open spec fn usage_identity_rule(
    id: Option<&str>,
    owner: Option<&str>,
    result: Option<UsageRowIdentity<'_>>,
) -> bool {
    &&& result.is_some() <==> id.is_some() && owner.is_some()
    &&& result matches Some(identity) ==> id == Some(identity.id) && owner == Some(identity.owner)
}

pub open spec fn usage_owner_scope_rule(owner: Option<&str>, filter: Option<(&str, &str)>) -> bool {
    &&& filter.is_some() <==> owner.is_some()
    &&& filter matches Some(key) ==> key.0@ == "owner"@ && Some(key.1) == owner
}

pub open spec fn usage_state_lookup_rule(sandbox_id: &str, key: (&str, &str)) -> bool {
    key.0@ == "_id"@ && key.1@ == sandbox_id@
}

pub open spec fn usage_custody_rule(continuation: bool, expected: u64, actual: u64, result: UsageCustody) -> bool {
    &&& result is Present <==> expected == actual
    &&& result is InvalidContinuation <==> expected != actual && continuation
    &&& result is ChangedDuringRead <==> expected != actual && !continuation
}

pub open spec fn usage_page_rule(limit: u16, cursor: Option<&[u8]>, admitted: bool) -> bool {
    admitted <==> 1 <= limit <= 200 && (cursor matches Some(bytes) ==> 1 <= bytes@.len() <= 256)
}

pub open spec fn usage_revision_rule(parsed: Option<i64>, revision: Option<i64>) -> bool {
    &&& revision.is_some() <==> (parsed matches Some(value) && value > 0)
    &&& revision matches Some(value) ==> parsed == Some(value)
}

pub open spec fn usage_lookahead_rule(limit: u16, lookahead: i64) -> bool {
    lookahead == limit + 1
}

pub open spec fn usage_retained_rule(rows: usize, limit: u16, count: (usize, bool)) -> bool {
    &&& count.1 <==> rows > limit
    &&& rows == count.0 + (if count.1 { 1int } else { 0int })
}

pub open spec fn usage_quantity_rule(quantity: StoredQuantity, result: Result<u64, QuantityRefusal>) -> bool {
    let value = match quantity {
        StoredQuantity::Signed32(value) => Some(value as int),
        StoredQuantity::Signed64(value) => Some(value as int),
        StoredQuantity::Other => None,
    };
    &&& result == Err(QuantityRefusal::InvalidType) <==> value.is_none()
    &&& result == Err(QuantityRefusal::Negative) <==> (value matches Some(signed) && signed < 0)
    &&& result matches Ok(number) ==> value == Some(number as int)
    &&& result.is_ok() <==> (value matches Some(signed) && signed >= 0)
}

pub open spec fn usage_summary_schema_rule(observed: Option<bool>, admitted: bool) -> bool {
    admitted <==> observed == Some(true)
}

}
