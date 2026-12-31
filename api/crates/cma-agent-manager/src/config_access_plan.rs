//! Exact retained access selection after decoding configuration.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("config_access_plan_spec.rs");

use crate::access_config_decision::{
    access_migration_bounds, access_wildcard_is_lone, all_access_agent_ids_valid,
    retained_origin_count_allowed,
};
use crate::config_token_order::sorted_unique_config_tokens;

// Rule — Apply migration bounds to the raw list, accept a lone wildcard or exact IDs, and sort unique values.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures access_migration_agents_rule(revision, agents@, selected),
))]
pub fn access_migration_agents(revision: u64, agents: &[String]) -> Option<Vec<&str>> {
    if !access_migration_bounds(revision, agents.len())
        || (!access_wildcard_is_lone(agents) && !all_access_agent_ids_valid(agents))
    {
        return None;
    }
    let mut values = Vec::with_capacity(agents.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= agents.len(), values.len() == index,
            values@.map_values(|v: &str| vstd::utf8::encode_utf8(v@))
                == agents@.take(index as int).map_values(|v: String| vstd::utf8::encode_utf8(v@)),
            2 <= revision <= i64::MAX as u64, 1 <= agents.len() <= 64,
            (agents.len() == 1 && agents@[0]@ == "*"@
                || forall|i: int| 0 <= i < agents.len() ==>
                    exact_access_agent_id(vstd::utf8::encode_utf8((#[trigger] agents@[i])@))),
        decreases agents.len() - index,
    ))]
    while index < agents.len() {
        let agent = agents[index].as_str();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = values@; }
        values.push(agent);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = agents@.take(index as int);
            assert(agents@.take(index + 1) =~= prefix.push(agents@[index as int]));
            before.lemma_push_map_commute(|v: &str| vstd::utf8::encode_utf8(v@), agent);
            prefix.lemma_push_map_commute(|v: String| vstd::utf8::encode_utf8(v@), agents@[index as int]);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof!{ assert(agents@.take(index as int) =~= agents@); }
    let selected = sorted_unique_config_tokens(&values);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(values@.map_values(|v: &str| vstd::utf8::encode_utf8(v@))
            =~= values@.map_values(|v: &str| v.spec_bytes()));
        assert(token_values(values@) == agents@.map_values(|v: String| vstd::utf8::encode_utf8(v@)).to_set());
        assert(token_values(selected@) == token_values(values@));
        assert(tokens_strictly_ascending(selected@));
    }
    Some(selected)
}

// Rule — Return each parsed canonical origin once, in first-occurrence order, if at most four are distinct.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures retained_origins_rule(origins@, selected),
))]
pub fn retained_origins(origins: &[String]) -> Option<Vec<&str>> {
    let mut unique = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= origins.len(),
            unique@.map_values(|v: &str| v@) == first_origin_values(origins@.take(index as int)),
        decreases origins.len() - index,
    ))]
    while index < origins.len() {
        let origin = origins[index].as_str();
        let mut cursor = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant cursor <= unique.len(),
                forall|i: int| 0 <= i < cursor ==> (#[trigger] unique@[i])@ != origin@,
            ensures cursor < unique.len() ==> unique@[cursor as int]@ == origin@,
            decreases unique.len() - cursor,
        ))]
        while cursor < unique.len() {
            if unique[cursor] == origin {
                break;
            }
            cursor += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! { let ghost before = unique@; }
        if cursor == unique.len() {
            unique.push(origin);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = origins@.take(index as int);
            assert(origins@.take(index + 1) =~= prefix.push(origins@[index as int]));
            reveal_with_fuel(first_origin_values, 2);
            if cursor == before.len() {
                before.lemma_push_map_commute(|v: &str| v@, origin);
                let mapped = before.map_values(|v: &str| v@);
                assert forall|i: int| 0 <= i < mapped.len() implies #[trigger] mapped[i] != origin@ by {
                    assert(mapped[i] == before[i]@);
                };
                assert(!mapped.contains(origin@));
            } else {
                let mapped = before.map_values(|v: &str| v@);
                assert(mapped[cursor as int] == origin@);
                assert(mapped.contains(origin@));
            }
            assert(origins@.take(index + 1).drop_last() =~= prefix);
            assert(origins@.take(index + 1).last() == origins@[index as int]);
            assert(unique@.map_values(|v: &str| v@) == first_origin_values(origins@.take(index + 1)));
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(origins@.take(index as int) =~= origins@); }
    if retained_origin_count_allowed(unique.len()) {
        Some(unique)
    } else {
        None
    }
}
