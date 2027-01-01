verus! {

pub open spec fn parent_key_rule(owner: &str, agent: &str, turn: Option<u64>, result: Option<ParentKey<'_>>) -> bool {
    let valid = crate::completeness_contract::text_valid(owner@)
        && crate::completeness_contract::text_valid(agent@)
        && (turn matches Some(value) && value > 0);
    match result {
        Some(key) => valid && key.agent@ == agent@ && turn == Some(key.turn),
        None => !valid,
    }
}

pub open spec fn parent_period_rule(period: Option<u64>, shard: Option<u16>, result: bool) -> bool {
    result <==> (shard is Some ==> period is Some)
}

pub open spec fn absent_certification_rule(present: bool, result: bool) -> bool {
    result != present
}

pub open spec fn certification_version_rule(expected: u32, observed: u32, result: bool) -> bool {
    result <==> observed == expected
}

pub open spec fn stored_turn_digits(turn: u64) -> Seq<char>
    decreases turn,
{
    let digit = ((48 + turn % 10) as u8) as char;
    if turn < 10 { seq![digit] } else { stored_turn_digits(turn / 10).push(digit) }
}

pub open spec fn stored_turn_key_rule(agent: &str, turn: u64, key: Seq<char>) -> bool {
    key == "turn:"@ + agent@ + seq![':'] + stored_turn_digits(turn)
}

pub open spec fn stored_parent_key_match_rule(expected: &ParentKey<'_>, stored: Option<&str>, result: bool) -> bool {
    match stored {
        Some(key) => result <==> key@ == "turn:"@ + expected.agent@ + seq![':'] + stored_turn_digits(expected.turn),
        None => !result,
    }
}

}
