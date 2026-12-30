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

pub open spec fn namespace_mature_result(bound: i64, now: i64, result: bool) -> bool {
    result == (bound as int <= super::cutoff_at(now))
}

pub open spec fn before_retry_result(order: Ordering, result: bool) -> bool {
    result == (order is Less)
}

pub open spec fn reclamation_attempt_plan_result(result: ReclamationAttemptPlan) -> bool {
    result.attempts@ == seq![0u32, 1u32, 2u32, 3u32, 4u32]
        && result.exhausted == DocumentError::Unavailable
}

pub open spec fn write_failure_result(failure: WriteFailure, result: Result<(), DocumentError>) -> bool {
    &&& (result == Ok(())) == (failure == (WriteFailure::Driver { confirmed_retry: true }))
    &&& (failure == (WriteFailure::Driver { confirmed_retry: false })) ==> result == Err(DocumentError::Unavailable)
    &&& match failure {
        WriteFailure::Domain(error) => result == Err(error),
        WriteFailure::Driver { .. } => true,
    }
}

pub open spec fn binding_namespace_result<T>(
    required: bool, installed: Option<T>, bound: bool, namespace: Option<&str>,
    result: Result<Option<(T, &str)>, DocumentError>,
) -> bool {
    let read = installed.is_some() && (required || bound);
    let absent = !installed.is_some() && required || read && namespace.is_none();
    if absent {
        result == Err(DocumentError::Unavailable)
    } else if read {
        result == Ok(Some((installed.unwrap(), namespace.unwrap())))
    } else {
        result == Ok(None)
    }
}

pub open spec fn reclamation_cursor_result(
    lane: ScanLane,
    generations: Result<bool, DocumentError>,
    key: CursorKey,
    serial: DecodedField<i64>,
    result: Result<(Option<String>, u64), DocumentError>,
) -> bool {
    match generations {
        Err(error) => result == Err(error),
        Ok(false) => result == Err(DocumentError::Unavailable),
        Ok(true) => match (key, serial) {
            (CursorKey::Other, _) | (_, DecodedField::Malformed) =>
                result == Err(DocumentError::Corrupt),
            (key, serial) => {
                let key = match key { CursorKey::Text(value) => Some(value), _ => None };
                let serial = match serial { DecodedField::Value(value) => Some(value), _ => None };
                super::scan_position_result(lane, key, serial, result)
            }
        }
    }
}

pub open spec fn reclamation_effect_page_result(
    ready: Result<bool, DocumentError>,
    result: Result<Option<ReclamationEffectPage>, DocumentError>,
) -> bool {
    match ready {
        Err(error) => result == Err(error),
        Ok(false) => result == Ok(None),
        Ok(true) => result is Ok && result->Ok_0 is Some
            && result->Ok_0->Some_0.lane is Effect && result->Ok_0->Some_0.limit == 4,
    }
}

pub open spec fn reclamation_effect_entry_result<K>(
    key: K, recorded: Result<(), DocumentError>, retry_order: Ordering,
    result: Result<(K, bool), DocumentError>,
) -> bool {
    match recorded {
        Ok(()) => result == Ok((key, !(retry_order is Less))),
        Err(error) => result == Err(error),
    }
}

pub open spec fn legacy_reclamation_claim_result(
    unchanged: bool, marker: Option<bool>, bound: i64, now: i64,
    result: Result<Option<LegacyClaim>, DocumentError>,
) -> bool {
    if !unchanged {
        result == Ok(None)
    } else if marker == Some(false) {
        result == Err(DocumentError::Corrupt)
    } else if bound as int <= super::cutoff_at(now) {
        &&& result is Ok && result->Ok_0 is Some
        &&& result->Ok_0->Some_0.marker_present == marker.is_some()
        &&& result->Ok_0->Some_0.mature_before as int == super::cutoff_at(now)
    } else {
        result == Ok(None)
    }
}
}
