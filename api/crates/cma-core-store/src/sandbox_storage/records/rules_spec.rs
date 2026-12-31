verus! {
    pub open spec fn sandbox_signed_field_rule(observed: Option<i64>, expected: i64, matches: bool) -> bool {
        matches == (observed matches Some(value) && value as int == expected as int)
    }
}
