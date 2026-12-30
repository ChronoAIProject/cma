//! Validate identifiers returned by a provider and complete provider inventories.
use super::{
    provider_keys::parse_bot_key_name,
    provider_observation::{matches_route, Route},
    transport::{inventory_complete, key_custody_allowed, KeyPolicy, KeyRole},
};
use cma_auth::rules::valid_provider_key_id;
use std::collections::HashSet;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_inventory_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    #[allow(unused_macros)]
    macro_rules! proof_decl {
        ($($tokens:tt)*) => {};
    }
    pub(super) use {proof, proof_decl};
}
#[allow(unused_imports)]
use proof_annotations::*;

// Rule — Provider resource IDs use the key alphabet and may not be relative path segments.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures provider_identifier_rule(id, valid)))]
pub fn valid_provider_id(id: &str) -> bool {
    id != "." && id != ".." && valid_provider_key_id(id)
}

// Rule — An inadmissible identifier returns the caller's exact error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_identifier_result_rule(id, refusal, result)))]
pub fn provider_identifier_result<E>(id: &str, refusal: E) -> Result<(), E> {
    if valid_provider_id(id) {
        Ok(())
    } else {
        Err(refusal)
    }
}

// Rule — Insert an identifier once and report precisely whether it was new.
#[cfg_attr(verus_keep_ghost, verus_spec(inserted =>
    requires hash_set_inv(old(seen)),
    ensures inventory_insert_rule(old(seen).deep_view(), id@, final(seen).deep_view(), inserted),
        hash_set_inv(final(seen))
))]
pub fn insert_inventory_id(seen: &mut HashSet<String>, id: String) -> bool {
    proof_decl! {
        let ghost previous = *seen;
        let ghost key = id;
    }
    let inserted = seen.insert(id);
    proof! {
        reveal(obeys_deep_eq);
        assert(obeys_deep_eq::<String>());
        lemma_hash_set_insert_ensures_if_obeys_deep_eq(&previous, &*seen, key, inserted);
    }
    inserted
}

// Rule — Every provider ID must be admissible and must occur only once in the inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures distinct_ids_rule(ids@, valid)))]
pub fn valid_distinct_provider_ids(ids: &[&str]) -> bool {
    let mut seen: HashSet<String> = HashSet::new();
    let mut index = 0;
    proof! {
        assert(hash_set_inv(&seen));
        assert(seen.deep_view() =~= Set::<Seq<char>>::empty());
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= ids.len(),
            valid_distinct_prefix(ids@, index as int),
            hash_set_inv(&seen),
            forall |text: Seq<char>| #[trigger] seen.deep_view().contains(text)
                == observed_text(ids@, index as int, text),
        decreases ids.len() - index
    ))]
    while index < ids.len() {
        let id = ids[index];
        if !valid_provider_id(id) {
            proof! { assert(!provider_identifier_rule(ids@[index as int], true)); }
            return false;
        }
        proof_decl! { let ghost prior = seen.deep_view(); }
        let inserted = insert_inventory_id(&mut seen, id.to_owned());
        if !inserted {
            proof! {
                assert(observed_text(ids@, index as int, id@));
                assert(exists |previous: int| 0 <= previous < index && ids@[previous]@ == ids@[index as int]@);
            }
            return false;
        }
        proof! {
            assert forall |previous: int| 0 <= previous < index implies ids@[previous]@ != id@ by {
                assert(prior.contains(ids@[previous]@));
            }
            assert(valid_distinct_prefix(ids@, index as int + 1));
            assert forall |text: Seq<char>| #[trigger] seen.deep_view().contains(text)
                == observed_text(ids@, index as int + 1, text) by {
                assert(prior.contains(text) == observed_text(ids@, index as int, text));
                assert(seen.deep_view().contains(text) == (text == id@ || prior.contains(text)));
                if text == id@ {
                    assert(observed_text(ids@, index as int + 1, text));
                } else {
                    if observed_text(ids@, index as int + 1, text) {
                        let previous = choose |previous: int| 0 <= previous <= index
                            && ids@[previous]@ == text;
                        assert(previous < index);
                        assert(observed_text(ids@, index as int, text));
                    }
                    if observed_text(ids@, index as int, text) {
                        let previous = choose |previous: int| 0 <= previous < index
                            && ids@[previous]@ == text;
                        assert(0 <= previous < index + 1);
                        assert(observed_text(ids@, index as int + 1, text));
                    }
                }
            }
        }
        index += 1;
    }
    true
}

// Rule — A complete inventory contains the advertised number of distinct and valid IDs within the provider limit.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures complete_inventory_rule(total, ids@, complete)))]
pub fn complete_provider_inventory(total: u64, ids: &[&str]) -> bool {
    inventory_complete(total, ids.len()) && valid_distinct_provider_ids(ids)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RouteReadback {
    Accepted,
    InvalidId,
    CustodyMismatch,
}

// Rule — An invalid route ID takes precedence over every disagreement with the Bot's route authority.
#[cfg_attr(verus_keep_ghost, verus_spec(state => ensures route_readback_rule(route, bot, held@, state)))]
pub fn route_readback(route: &Route, bot: &str, held: &[String]) -> RouteReadback {
    if !valid_provider_id(route.id.as_str()) {
        RouteReadback::InvalidId
    } else if !matches_route(route, bot, held) {
        RouteReadback::CustodyMismatch
    } else {
        RouteReadback::Accepted
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderKeyFacts<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub owner_matches: bool,
    pub scope: &'a str,
    pub all_services: bool,
    pub all_nodes: bool,
    pub auto_connected_services: bool,
    pub purpose: &'a str,
    pub scheduled_write: bool,
    pub bindings: u64,
    pub services: usize,
    pub nodes: &'a [&'a str],
    pub platform: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum KeyReadback {
    Accepted(KeyRole),
    InvalidId,
    Forbidden,
}

// Rule — Refuse malformed IDs first, then require the exact Bot name and the grants permitted by its parsed role.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_key_readback_rule(bot, generation, facts, result)))]
pub fn provider_key_readback(
    bot: &str,
    generation: u64,
    facts: ProviderKeyFacts<'_>,
) -> KeyReadback {
    if !valid_provider_id(facts.id) {
        return KeyReadback::InvalidId;
    }
    let Some(role) = parse_bot_key_name(bot, generation, facts.name) else {
        return KeyReadback::Forbidden;
    };
    let allowed = key_custody_allowed(KeyPolicy {
        owner_matches: facts.owner_matches,
        scope: facts.scope,
        all_services: facts.all_services,
        all_nodes: facts.all_nodes,
        auto_connected_services: facts.auto_connected_services,
        exact_node_ids: valid_distinct_provider_ids(facts.nodes),
        purpose: facts.purpose,
        scheduled_write: facts.scheduled_write,
        bindings: facts.bindings,
        role: &role,
        services: facts.services,
        nodes: facts.nodes.len(),
        platform: facts.platform,
    });
    if allowed {
        KeyReadback::Accepted(role)
    } else {
        KeyReadback::Forbidden
    }
}
