verus! {

pub open spec fn stored_value_rule<T>(found: bool, is_null: bool, null: StoredNull, typed: Option<T>, value: StoredValue<T>) -> bool {
    value == if !found {
        StoredValue::Absent
    } else if typed is Some {
        StoredValue::Present(typed->0)
    } else if is_null && null is IsAbsent {
        StoredValue::Absent
    } else {
        StoredValue::Malformed
    }
}

pub open spec fn readable_value_rule<T, E>(value: StoredValue<T>, malformed: E, read: Result<Option<T>, E>) -> bool {
    read == match value {
        StoredValue::Absent => Ok(None),
        StoredValue::Present(value) => Ok(Some(value)),
        StoredValue::Malformed => Err(malformed),
    }
}

} // verus!
