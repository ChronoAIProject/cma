use crate::completeness_contract::text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("stored_parent_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ParentKey<'a> {
    pub agent: &'a str,
    pub turn: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_key_rule(owner, agent, turn, result)))]
pub fn canonical_parent_key<'a>(
    owner: &str,
    agent: &'a str,
    turn: Option<u64>,
) -> Option<ParentKey<'a>> {
    let Some(turn) = turn else {
        return None;
    };
    if turn == 0 || !text(owner) || !text(agent) {
        return None;
    }
    Some(ParentKey { agent, turn })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    parent_period_rule(period, shard, result),
))]
pub fn valid_parent_period(period: Option<u64>, shard: Option<u16>) -> bool {
    period.is_some() || shard.is_none()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    absent_certification_rule(present, result),
))]
pub fn accepts_absent_certification(present: bool) -> bool {
    !present
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    certification_version_rule(expected, observed, result),
))]
pub fn matches_certification_version(expected: u32, observed: u32) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures stored_turn_key_rule(agent, turn, result@),
    decreases turn,
))]
pub fn format_turn_key(agent: &str, turn: u64) -> String {
    let mut key = if turn >= 10 {
        format_turn_key(agent, turn / 10)
    } else {
        let mut prefix = "turn:".to_owned();
        prefix.push_str(agent);
        prefix.push(':');
        prefix
    };
    key.push((b'0' + (turn % 10) as u8) as char);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_with_fuel(stored_turn_digits, 2);
        assert(key@ =~= "turn:"@ + agent@ + seq![':'] + stored_turn_digits(turn));
    }
    key
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires expected.turn > 0,
    ensures stored_parent_key_match_rule(expected, stored, result),
))]
pub fn matches_stored_turn_key(expected: &ParentKey<'_>, stored: Option<&str>) -> bool {
    match stored {
        Some(key) => key == format_turn_key(expected.agent, expected.turn).as_str(),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_parent_key_and_certification_presence_are_exact() {
        let key = canonical_parent_key("fixture-owner", "fixture:agent", Some(u64::MAX)).unwrap();
        assert_eq!(key.agent, "fixture:agent");
        assert_eq!(key.turn, u64::MAX);
        assert_eq!(
            format_turn_key(key.agent, key.turn),
            "turn:fixture:agent:18446744073709551615"
        );
        assert_eq!(format_turn_key(key.agent, 0), "turn:fixture:agent:0");
        assert!(matches_stored_turn_key(
            &key,
            Some("turn:fixture:agent:18446744073709551615")
        ));
        assert!(!matches_stored_turn_key(
            &key,
            Some("turn:fixture:agent:018446744073709551615")
        ));
        assert!(!matches_stored_turn_key(&key, None));
        assert!(canonical_parent_key(" fixture-owner", key.agent, Some(2)).is_none());
        assert!(canonical_parent_key("fixture-owner", "bad\u{0085}agent", Some(2)).is_none());
        assert!(canonical_parent_key("fixture-owner", key.agent, Some(0)).is_none());
        assert!(canonical_parent_key("fixture-owner", key.agent, None).is_none());
        assert!(valid_parent_period(None, None));
        assert!(valid_parent_period(Some(0), Some(0)));
        assert!(!valid_parent_period(None, Some(0)));
        assert!(accepts_absent_certification(false));
        assert!(!accepts_absent_certification(true));
    }

    #[test]
    fn stored_certification_rejects_other_wire_versions() {
        assert!(matches_certification_version(1, 1));
        assert!(matches_certification_version(2, 2));
        assert!(!matches_certification_version(1, 2));
        assert!(!matches_certification_version(2, 1));
        assert!(!matches_certification_version(2, u32::MAX));
    }
}
