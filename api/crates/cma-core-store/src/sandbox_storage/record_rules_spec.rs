verus! {

pub open spec fn stored_text_rule(stored: Option<&str>, expected: &str, matches: bool) -> bool {
    matches == (stored is Some && stored->0@ == expected@)
}

pub open spec fn stored_number_rule(stored: Option<i64>, expected: i64, matches: bool) -> bool {
    matches == (stored == Some(expected))
}

pub open spec fn stored_field_rule<T>(value: Option<T>, field: StoredField<T>) -> bool {
    match field {
        StoredField::Value(stored) => value == Some(stored),
        StoredField::Null => value is None,
    }
}

pub open spec fn topology_prefix_rule(answered: bool, prefix: &str) -> bool {
    prefix@ == (if answered { ""@ } else { "inspect Mongo transaction topology: "@ })
}

} // verus!
