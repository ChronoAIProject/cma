verus! {

pub open spec fn stored_debt_key_matches_rule(observed: &str, expected: &str, matches: bool) -> bool {
    matches <==> observed@ == expected@
}

pub open spec fn stored_debt_shard_matches_rule(stored: i64, assigned: i64, matches: bool) -> bool {
    matches <==> stored == assigned
}

}
