verus! {

pub open spec fn decoded_field_result<T>(present: bool, value: Option<T>, result: DecodedField<T>) -> bool {
    &&& (result is Malformed) == (value is None && present)
    &&& (result is Missing) == (value is None && !present)
    &&& value is Some ==> result == DecodedField::Value(value->Some_0)
}

pub open spec fn authority_lease_result(
    holder: DecodedField<&str>, until: DecodedField<i64>, result: Result<Option<LeaseFields>, DocumentError>,
) -> bool {
    &&& (result == Ok(None)) == (holder is Missing && until is Missing)
    &&& (result is Ok && result->Ok_0 is Some) == (holder is Value && until is Value)
    &&& match (holder, until) {
        (DecodedField::Value(name), DecodedField::Value(time)) => {
            let lease = result->Ok_0->Some_0;
            lease.holder@ == name@ && lease.until == time
        },
        _ => true,
    }
    &&& result is Err ==> result->Err_0 == DocumentError::Corrupt
}

pub open spec fn authority_key_result(source: &DocumentSourceReservation, result: AuthorityKey) -> bool {
    &&& result.prefix@ == "source_commit"@
    &&& result.owner@ == source.owner_hash@
    &&& result.document@ == source.document_id@
    &&& result.sha256@ == source.sha256@
}

pub open spec fn authority_condition_result(authority: &Authority, result: AuthorityCondition) -> bool {
    &&& authority_key_result(&authority.source, result.key)
    &&& result.schema == 1
    &&& result.version == 1
    &&& super::state_tag_result(authority.state, result.state)
    &&& result.generation == authority.generation as i64
    &&& result.reservation@ == authority.reservation@
    &&& result.fence == authority.fence as i64
}

pub open spec fn legacy_condition_result(source: &DocumentSourceReservation, result: LegacyCondition) -> bool {
    &&& authority_key_result(source, result.key)
    &&& result.schema == 1
    &&& !result.version_exists
}

pub open spec fn terminal_lookup_result(state: SourceState, active: bool, result: bool) -> bool {
    result == (state is Published && !active)
}

pub open spec fn cursor_field_result<T>(field: DecodedField<T>, result: Result<Option<T>, DocumentError>) -> bool {
    &&& (result == Ok(None)) == (field is Missing)
    &&& (result == Err(DocumentError::Corrupt)) == (field is Malformed)
    &&& match field {
        DecodedField::Value(value) => result == Ok(Some(value)),
        _ => true,
    }
}

pub open spec fn repair_resolution_result<Key>(
    lane: ScanLane, keys: &[Key], now: i64, result: Option<RepairResolution<Key>>,
) -> bool {
    &&& (result is None) == (keys@.len() == 0)
    &&& result is Some ==> {
        let plan = result->Some_0;
        plan.lane == lane && plan.keys@ == keys@ && plan.exclusive_millis == now && plan.age_operator@ == "$lt"@
    }
}

pub open spec fn namespace_mature_result(bound: i64, cutoff: i64, result: bool) -> bool {
    result == (bound <= cutoff)
}

pub open spec fn before_retry_result(order: Ordering, result: bool) -> bool {
    result == (order is Less)
}

}
