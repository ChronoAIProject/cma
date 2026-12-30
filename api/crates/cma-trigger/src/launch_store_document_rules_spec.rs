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

pub open spec fn launch_mutation_version_result(version: u64, accepted: bool) -> bool {
    accepted == (version >= 1)
}

pub open spec fn stored_nullable_text_result(
    observed: StoredNullable<&str>, expected: Option<&str>, accepted: bool,
) -> bool {
    &&& observed is Null ==> accepted == (expected is None)
    &&& match observed {
        StoredNullable::Value(actual) => accepted == (expected is Some && actual@ == expected->0@),
        _ => true,
    }
    &&& (observed is Missing || observed is InvalidType) ==> !accepted
}

pub open spec fn stored_nullable_integer_result(
    observed: StoredNullable<i64>, expected: Option<i64>, accepted: bool,
) -> bool {
    &&& observed is Null ==> accepted == (expected is None)
    &&& match observed {
        StoredNullable::Value(actual) => accepted == (expected == Some(actual)),
        _ => true,
    }
    &&& (observed is Missing || observed is InvalidType) ==> !accepted
}

pub open spec fn home_capacity_marker_result(observed: StoredHomeCapacity, result: Option<bool>) -> bool {
    &&& (result == Some(false)) == (observed == StoredHomeCapacity::Missing)
    &&& (result == Some(true)) == (observed == StoredHomeCapacity::Flag(true))
    &&& (result is None) == (observed == StoredHomeCapacity::InvalidType || observed == StoredHomeCapacity::Flag(false))
}
}
