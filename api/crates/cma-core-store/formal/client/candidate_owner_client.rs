use cma_core_store::sandbox_transactions::candidate_owner_rules::{ended_members, foreign_holders, holder_selected, HolderRow};
use vstd::prelude::*;

verus! {
    pub fn only_another_live_holder_is_asked_for(shards: &[u16], nothing: &[u16], own: &str, other: &str, now_ms: i64)
        requires shards@.len() > 0, nothing@.len() == 0, own@ != other@,
    {
        let asked = foreign_holders(shards, own, now_ms);
        let unasked = foreign_holders(nothing, own, now_ms);
        let ghost live = HolderRow { shard: shards@[0], status: "pausing"@, phase: "executing"@, holder: other@, until_ms: now_ms + 1 };
        let ghost ended = HolderRow { until_ms: now_ms as int, ..live };
        let ghost mine = HolderRow { holder: own@, ..live };
        proof { assert(shards@.contains(shards@[0])); }
        assert(unasked is None && asked is Some && holder_selected(asked->0, live) && !holder_selected(asked->0, ended) && !holder_selected(asked->0, mine)); // checks foreign_holders_rule with candidate_owner_client::only_another_live_holder_is_asked_for in sandbox_claim_rules::only_another_live_holder_is_asked_for
    }

    pub fn no_member_is_read_without_a_name(members: &[u64], nothing: &[u64])
        requires members@.len() > 0, nothing@.len() == 0,
    {
        let asked = ended_members(members);
        let unasked = ended_members(nothing);
        assert(unasked is None && asked is Some && asked->0.members@ == members@ && asked->0.text_type@ == "string"@ && asked->0.expired@ == "expires_at"@); // checks ended_members_rule with candidate_owner_client::no_member_is_read_without_a_name in sandbox_claim_rules::no_member_is_read_without_a_name
    }
}
