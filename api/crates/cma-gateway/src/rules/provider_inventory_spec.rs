use vstd::prelude::{proof, proof_decl};
use vstd::laws_eq::obeys_deep_eq;
use vstd::std_specs::hash::{hash_set_inv, lemma_hash_set_insert_ensures_if_obeys_deep_eq};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

broadcast use vstd::std_specs::hash::group_hash_axioms;

pub open spec fn provider_identifier_rule(id: &str, valid: bool) -> bool {
    valid == valid_identifier_text(id@)
}

pub open spec fn valid_identifier_text(chars: Seq<char>) -> bool {
    cma_auth::rules::provider_key_id_rule(vstd::utf8::encode_utf8(chars))
        && chars != "."@ && chars != ".."@
}

pub open spec fn provider_identifier_result_rule<E>(id: &str, error: E, result: Result<(), E>) -> bool {
    if valid_identifier_text(id@) { result == Ok(()) } else { result == Err(error) }
}

pub open spec fn inventory_insert_rule(before: Set<Seq<char>>, id: Seq<char>, after: Set<Seq<char>>, inserted: bool) -> bool {
    after == before.insert(id) && inserted == !before.contains(id)
}

pub open spec fn observed_text(ids: Seq<&str>, end: int, text: Seq<char>) -> bool {
    exists |index: int| 0 <= index < end && ids[index]@ == text
}

pub open spec fn valid_distinct_prefix(ids: Seq<&str>, count: int) -> bool {
    &&& forall |i: int| 0 <= i < count ==> provider_identifier_rule(#[trigger] ids[i], true)
    &&& forall |i: int, j: int| 0 <= i < j < count ==> ids[i]@ != ids[j]@
}

pub open spec fn distinct_ids_rule(ids: Seq<&str>, valid: bool) -> bool {
    valid == valid_distinct_prefix(ids, ids.len() as int)
}

pub open spec fn complete_inventory_rule(total: u64, ids: Seq<&str>, complete: bool) -> bool {
    complete == (ids.len() == total && total <= 1000 && valid_distinct_prefix(ids, ids.len() as int))
}

pub open spec fn provider_key_readback_rule(
    bot: &str, generation: u64, key: ProviderKeyFacts, state: KeyReadback,
) -> bool {
    let bot_id = bot.spec_bytes();
    let name = key.name.spec_bytes();
    let required_grants = key.owner_matches && key.scope@ == "proxy read"@
        && key.purpose@ == "general"@ && valid_distinct_prefix(key.nodes@, key.nodes.len() as int);
    let excessive = key.all_services || key.all_nodes || key.auto_connected_services
        || key.scheduled_write || key.bindings != 0;
    let route_platform = match key.platform { Some(value) => value@ == "generic"@, None => false };
    let route_restricted = key.services == 0 && key.nodes.len() == 0 && route_platform;
    let agent = super::provider_keys::bot_key_name_rule(bot_id, generation, name, Some(KeyRole::Agent));
    let route = super::provider_keys::bot_key_name_rule(bot_id, generation, name, Some(KeyRole::Route));
    let id = valid_identifier_text(key.id@);
    let admissible = id && required_grants && !excessive;
    match state {
        KeyReadback::Accepted(KeyRole::Agent) => admissible && agent,
        KeyReadback::Accepted(KeyRole::Route) => admissible && route && route_restricted,
        KeyReadback::InvalidId => !id,
        KeyReadback::Forbidden => id && !(admissible && (agent || (route && route_restricted))),
    }
}

pub open spec fn route_readback_rule(route: &Route, bot: &str, held: Seq<String>, state: RouteReadback) -> bool {
    let valid = valid_identifier_text(route.id@);
    let authorized = super::provider_observation::observed_route_rule(route, bot, held, true);
    (state is InvalidId) == !valid && (state is Accepted) == (valid && authorized)
}

}
