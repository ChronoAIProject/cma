verus! {

pub open spec fn migration_position_rule(ids: &[&str], requested: &str, found: Option<usize>) -> bool {
    match found {
        Some(index) => index < ids@.len() && ids@[index as int]@ == requested@
            && forall |i: int| 0 <= i < index ==> #[trigger] ids@[i]@ != requested@,
        None => forall |i: int| 0 <= i < ids@.len() ==> #[trigger] ids@[i]@ != requested@,
    }
}

pub open spec fn checksum_matches_rule(supplied: &str, expected: &str, matches: bool) -> bool {
    matches == (supplied@ == expected@)
}

pub open spec fn completion_state_rule(
    completed: Option<bool>, receipt: Receipt, result: Result<bool, &'static str>,
) -> bool {
    &&& (result == Ok(false)) == (completed == Some(false) && receipt is Missing)
    &&& (result == Ok(true)) == (completed == Some(true) && receipt is Text)
    &&& (result == Err("migration completion malformed")) == (completed is None)
    &&& (result == Err("migration completion receipt missing or premature"))
        == (completed is Some && !(completed == Some(false) && receipt is Missing)
            && !(completed == Some(true) && receipt is Text))
}

pub open spec fn next_fence_matches_rule(previous: i64, claimed: i64, valid: bool) -> bool {
    valid == (claimed as int == previous as int + 1)
}

pub open spec fn require_one_match_rule<E>(count: u64, refusal: E, result: Result<(), E>) -> bool {
    result == if count == 1 { Ok(()) } else { Err(refusal) }
}

pub open spec fn effect_count_rule(completed: bool, count: Option<i64>, max: i64, valid: bool) -> bool {
    valid == ((count is None && !completed)
        || exists|value: i64| count == Some(value) && 0 <= value <= max)
}

pub open spec fn existing_namespace_rule(command_code: Option<i32>, allowed: bool) -> bool {
    allowed == (command_code == Some(48i32))
}

} // verus!
