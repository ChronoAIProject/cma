verus! {

pub open spec fn event_sequence_positive_result(sequence: u64, accepted: bool) -> bool {
    accepted == (sequence >= 1)
}

pub open spec fn stored_text_field_result(observed: Option<&str>, expected: &str, accepted: bool) -> bool {
    &&& accepted ==> observed is Some
    &&& observed is Some ==> accepted == (observed->0@ == expected@)
}

pub open spec fn stored_integer_field_result(observed: Option<i64>, expected: i64, accepted: bool) -> bool {
    &&& accepted ==> observed is Some
    &&& observed is Some ==> accepted == (observed->0 == expected)
}

pub open spec fn home_capacity_marker_result(observed: StoredHomeCapacity, result: Option<bool>) -> bool {
    &&& (result == Some(false)) == (observed == StoredHomeCapacity::Missing)
    &&& (result == Some(true)) == (observed == StoredHomeCapacity::Flag(true))
    &&& (result is None) == (observed == StoredHomeCapacity::InvalidType || observed == StoredHomeCapacity::Flag(false))
}
}
