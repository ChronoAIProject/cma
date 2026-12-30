use cma_core_store::command_guild_turn::rules::*;
use vstd::prelude::*;

verus! {
    fn signed_turn(lookup: Lookup, active: Option<u64>) {
        let exact = running_turn(Lookup::Steer, Some(i64::MAX as u64));
        assert(exact == Some(i64::MAX)); // checks guild_turn_rule with command_guild_turn_client::signed_turn in command_guild_turn::query_is_exact_and_turn_must_fit_signed_storage
        let overflow = running_turn(Lookup::Inspect, Some(i64::MAX as u64 + 1));
        assert(overflow.is_none());
        let other = running_turn(Lookup::OtherCommand, Some(4));
        assert(other.is_none());
        let inspected = !matches!(lookup, Lookup::OtherCommand);
        let selected = running_turn(lookup, active);
        assert(selected.is_some() <==> inspected && active.is_some() && active.unwrap() <= i64::MAX as u64);
        if let Some(turn) = selected {
            assert(turn as int == active.unwrap() as int);
        }
    }

    fn authority_prefix(authority: &[u8], prefix: &[u8]) {
        let grant = prefix_end(&[4u8, 5, 6], &[4u8, 5]);
        assert(grant == Some(2)); // checks guild_authority_prefix_rule with command_guild_turn_client::authority_prefix in command_guild_turn::grant_keeps_the_exact_utf8_suffix_and_refuses_other_authorities
        let unrelated = prefix_end(&[4u8, 5, 6], &[4u8, 6]);
        assert(unrelated.is_none());
        let result = prefix_end(authority, prefix);
        assert(result.is_none() <==> prefix@.len() > authority@.len()
            || (exists |i: int| 0 <= i < prefix@.len() && #[trigger] authority@[i] != prefix@[i]));
        if let Some(offset) = result {
            assert(offset as int == prefix@.len());
        }
    }
}
