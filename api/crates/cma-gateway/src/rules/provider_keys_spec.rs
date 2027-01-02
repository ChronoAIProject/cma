use vstd::prelude::proof;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn key_prefix_at(value: Seq<u8>, offset: int, field: Seq<u8>) -> bool {
    0 <= offset && offset + field.len() <= value.len()
        && forall |i: int| 0 <= i < field.len() ==> value[offset + i] == field[i]
}

pub open spec fn key_field_rule(value: Seq<u8>, offset: usize, field: Seq<u8>, result: Option<usize>) -> bool {
    match result {
        Some(end) => key_prefix_at(value, offset as int, field) && end == offset + field.len(),
        None => !key_prefix_at(value, offset as int, field),
    }
}

pub open spec fn decimal_prefix_value(name: Seq<u8>, offset: int, width: nat) -> Option<int>
    decreases width
{
    if offset < 0 || offset + width > name.len() { None }
    else if width == 0 { Some(0) }
    else {
        let digit = name[offset + width - 1];
        match decimal_prefix_value(name, offset, (width - 1) as nat) {
            Some(value) if 48 <= digit <= 57 => Some(10 * value + digit as int - 48),
            _ => None,
        }
    }
}

pub open spec fn permissible_generation_prefix(name: Seq<u8>, offset: int, width: nat, current: u64) -> bool {
    match decimal_prefix_value(name, offset, width) {
        Some(value) => value <= current,
        None => false,
    }
}

pub open spec fn canonical_retained_generation(name: Seq<u8>, offset: int, current: u64) -> Option<int> {
    if 0 <= offset < name.len() && 49 <= name[offset] <= 57
        && (forall |width: nat| width <= name.len() - offset
            ==> permissible_generation_prefix(name, offset, width, current)) {
        decimal_prefix_value(name, offset, (name.len() - offset) as nat)
    } else { None }
}

pub open spec fn bounded_generation_rule(name: Seq<u8>, offset: usize, current: u64, result: Option<u64>) -> bool {
    match result {
        Some(value) => canonical_retained_generation(name, offset as int, current) == Some(value as int),
        None => canonical_retained_generation(name, offset as int, current) is None,
    }
}

pub open spec fn bot_key_role_word_rule(role: KeyRole, word: &str) -> bool {
    (role is Agent ==> word@ == "agent"@) && (role is Route ==> word@ == "route"@)
}

pub open spec fn bot_key_name_rule(bot: Seq<u8>, current: u64, name: Seq<u8>, result: Option<KeyRole>) -> bool {
    let prefix = key_prefix_at(name, 0, seq![99u8, 109u8, 97u8, 58u8, 98u8, 111u8, 116u8, 58u8])
        && key_prefix_at(name, 8, bot) && key_prefix_at(name, 8 + bot.len() as int, seq![58u8]);
    let agent = key_prefix_at(name, 9 + bot.len() as int, seq![97u8, 103u8, 101u8, 110u8, 116u8, 58u8]);
    let route = key_prefix_at(name, 9 + bot.len() as int, seq![114u8, 111u8, 117u8, 116u8, 101u8, 58u8]);
    let generation = canonical_retained_generation(name, 15 + bot.len() as int, current) is Some;
    match result {
        Some(KeyRole::Agent) => prefix && agent && generation,
        Some(KeyRole::Route) => prefix && route && generation,
        None => !(prefix && (agent || route) && generation),
    }
}

pub open spec fn route_credential_rule(connection: bool, id: Option<&str>, has_hash: bool, result: RouteCredential) -> bool {
    match result {
        RouteCredential::Connection => connection && id is None && !has_hash,
        RouteCredential::Retained(key) => !connection && match id { Some(expected) => key@ == expected@, None => false },
        RouteCredential::Conflict => connection && (id is Some || has_hash),
        RouteCredential::Missing => !connection && id is None,
    }
}

pub open spec fn key_list_candidate_rule(active: bool, bot: &str, generation: u64, name: &str, candidate: bool) -> bool {
    let bot_bytes = bot.spec_bytes();
    let name_bytes = name.spec_bytes();
    candidate == (active && !bot_key_name_rule(bot_bytes, generation, name_bytes, None))
}


pub open spec fn key_candidate_positions_prefix(
    keys: Seq<(bool, &str)>, bot: &str, generation: u64,
    end: nat,
) -> Seq<usize>
    recommends end <= keys.len(),
    decreases end,
{
    if end == 0 {
        seq![]
    } else {
        let index = (end - 1) as int;
        let retained = key_candidate_positions_prefix(keys, bot, generation, index as nat);
        if key_list_candidate_rule(keys[index].0, bot, generation, keys[index].1, true) {
            retained.push(index as usize)
        } else {
            retained
        }
    }
}


pub open spec fn key_candidate_positions_rule(
    keys: Seq<(bool, &str)>, bot: &str, generation: u64, positions: Seq<usize>,
) -> bool {
    positions == key_candidate_positions_prefix(keys, bot, generation, keys.len())
}

}
