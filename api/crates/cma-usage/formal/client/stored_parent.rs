use cma_usage::completeness_contract::text_valid;
use cma_usage::budget::stored_parent_rules::{
    accepts_absent_certification, canonical_parent_key,
    format_turn_key, matches_certification_version, matches_stored_turn_key, stored_turn_digits,
    valid_parent_period, ParentKey,
};
use vstd::prelude::*;

verus! {

pub fn check_parent_scope(owner: &str, agent: &str)
    requires text_valid(owner@), text_valid(agent@),
{
    let key = canonical_parent_key(owner, agent, Some(2));
    assert(key.is_some()); // checks parent_key_rule as stored_parent_key_scope with check_parent_scope in budget::stored_parent_rules::tests::stored_parent_key_and_certification_presence_are_exact
    let key = key.unwrap();
    assert(key.agent@ == agent@ && key.turn == 2);
    let absent_turn = canonical_parent_key(owner, agent, None);
    assert(absent_turn.is_none());
    let zero_turn = canonical_parent_key(owner, agent, Some(0));
    assert(zero_turn.is_none());
}

pub fn check_parent_period() {
    let legacy = valid_parent_period(None, None);
    assert(legacy); // checks parent_period_rule as stored_parent_period with check_parent_period in budget::stored_parent_rules::tests::stored_parent_key_and_certification_presence_are_exact
    let period_without_shard = valid_parent_period(Some(0), None);
    assert(period_without_shard);
    let shard_without_period = valid_parent_period(None, Some(0));
    assert(!shard_without_period);
}

pub fn check_certification_presence() {
    let absent = accepts_absent_certification(false);
    assert(absent); // checks absent_certification_rule as stored_parent_absence with check_certification_presence in budget::stored_parent_rules::tests::stored_parent_key_and_certification_presence_are_exact
    let unexpected_field = accepts_absent_certification(true);
    assert(!unexpected_field);
}

pub fn check_wire_version() {
    let correct = matches_certification_version(2, 2);
    assert(correct); // checks certification_version_rule as stored_certification_version with check_wire_version in budget::stored_parent_rules::tests::stored_certification_rejects_other_wire_versions
    let wrong = matches_certification_version(2, 1);
    assert(!wrong);
}

pub fn check_formatted_turn_key() {
    proof {
        reveal_strlit("turn:");
        reveal_strlit("fixture:agent");
        reveal_strlit("turn:fixture:agent:2");
        reveal_strlit("turn:fixture:agent:12");
        reveal_strlit("turn:fixture:agent:0");
        reveal_with_fuel(stored_turn_digits, 3);
        assert(stored_turn_digits(12) =~= seq!['1', '2']);
        assert("turn:"@ + "fixture:agent"@ + seq![':', '1', '2'] =~= "turn:fixture:agent:12"@);
    }
    let formatted = format_turn_key("fixture:agent", 2);
    assert(formatted@ == "turn:fixture:agent:2"@);
    let multiple_digits = format_turn_key("fixture:agent", 12);
    assert(multiple_digits@ == "turn:fixture:agent:12"@);
    let zero = format_turn_key("fixture:agent", 0);
    assert(zero@ == "turn:fixture:agent:0"@); // checks stored_turn_key_rule as stored_turn_key_format with check_formatted_turn_key in budget::stored_parent_rules::tests::stored_parent_key_and_certification_presence_are_exact
}

pub fn check_stored_parent_key() {
    proof {
        reveal_strlit("turn:");
        reveal_strlit("fixture:agent");
        reveal_strlit("turn:fixture:agent:2");
        reveal_strlit("turn:fixture:agent:02");
        reveal_with_fuel(stored_turn_digits, 2);
        assert(stored_turn_digits(2) =~= seq!['2']);
        assert("turn:"@ + "fixture:agent"@ + seq![':', '2'] =~= "turn:fixture:agent:2"@);
        assert("turn:fixture:agent:2"@ != "turn:fixture:agent:02"@);
    }
    let key = ParentKey { agent: "fixture:agent", turn: 2 };
    assert(key.agent@ == "fixture:agent"@ && key.turn == 2);
    let spelling = format_turn_key(key.agent, key.turn);
    let stored = spelling.as_str();
    assert(stored@ == "turn:fixture:agent:2"@);
    let exact = matches_stored_turn_key(&key, Some(stored));
    assert(exact); // checks stored_parent_key_match_rule as stored_parent_key_match with check_stored_parent_key in budget::stored_parent_rules::tests::stored_parent_key_and_certification_presence_are_exact
    let padded = matches_stored_turn_key(&key, Some("turn:fixture:agent:02"));
    assert(!padded);
    let missing = matches_stored_turn_key(&key, None);
    assert(!missing);
}

}
