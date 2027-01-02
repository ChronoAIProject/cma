//! Decode provider Bot key names and enforce credential selection.
use super::transport::{key_generation_allowed, key_role, KeyRole};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_keys_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

// Rule — A key-name field must occur unchanged at the requested offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures key_field_rule(value@, offset, field@, result)))]
pub fn key_name_field(value: &[u8], offset: usize, field: &[u8]) -> Option<usize> {
    if offset > value.len() || field.len() > value.len() - offset {
        return None;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= field.len(), offset <= value.len(), field.len() <= value.len() - offset,
            forall |j: int| 0 <= j < i ==> value@[offset as int + j] == field@[j],
        decreases field.len() - i
    ))]
    while i < field.len() {
        if value[offset + i] != field[i] {
            proof! { assert(exists |j: int| 0 <= j < field.len() && value@[offset as int + j] != field@[j]); }
            return None;
        }
        i += 1;
    }
    Some(offset + field.len())
}

// Rule — A stored generation is a positive unpadded decimal no newer than the Bot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bounded_generation_rule(name@, offset, current, result)))]
pub fn bounded_generation(name: &[u8], offset: usize, current: u64) -> Option<u64> {
    if offset >= name.len() || !(b'1'..=b'9').contains(&name[offset]) {
        return None;
    }
    let mut i = offset;
    let mut parsed = 0_u64;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= name.len(), offset <= i, offset < name.len(), b'1' <= name@[offset as int] <= b'9',
            parsed <= current, i == offset || parsed > 0,
            decimal_prefix_value(name@, offset as int, (i - offset) as nat) == Some(parsed as int),
            forall |width: nat| width <= i - offset ==>
                permissible_generation_prefix(name@, offset as int, width, current),
        decreases name.len() - i
    ))]
    while i < name.len() {
        let digit = name[i];
        proof! { reveal_with_fuel(decimal_prefix_value, 2); }
        if !digit.is_ascii_digit() {
            proof! {
                assert(decimal_prefix_value(name@, offset as int, (i - offset + 1) as nat) is None);
                assert(!permissible_generation_prefix(name@, offset as int, (i - offset + 1) as nat, current));
            }
            return None;
        }
        let next = u128::from(parsed) * 10 + u128::from(digit - b'0');
        if next > u128::from(current) {
            proof! {
                assert(decimal_prefix_value(name@, offset as int, (i - offset + 1) as nat) == Some(next as int));
                assert(!permissible_generation_prefix(name@, offset as int, (i - offset + 1) as nat, current));
            }
            return None;
        }
        parsed = next as u64;
        i += 1;
        proof! {
            assert(decimal_prefix_value(name@, offset as int, (i - offset) as nat) == Some(parsed as int));
            assert(permissible_generation_prefix(name@, offset as int, (i - offset) as nat, current));
        }
    }
    if key_generation_allowed(parsed, current) {
        Some(parsed)
    } else {
        None
    }
}

// Rule — Emit the provider name's exact lowercase word for each Bot key role.
#[cfg_attr(verus_keep_ghost, verus_spec(word => ensures bot_key_role_word_rule(role, word)))]
pub fn bot_key_role_word(role: KeyRole) -> &'static str {
    match role {
        KeyRole::Agent => "agent",
        KeyRole::Route => "route",
    }
}

// Rule — Recognize only an exact Bot prefix and role with a retained generation.
#[allow(
    clippy::byte_char_slices,
    reason = "Verus checks each byte of the provider literal explicitly"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bot_key_name_rule(bot.spec_bytes(), generation, name.spec_bytes(), result)))]
pub fn parse_bot_key_name(bot: &str, generation: u64, name: &str) -> Option<KeyRole> {
    let bytes = name.as_bytes();
    let bot_start = key_name_field(bytes, 0, &[b'c', b'm', b'a', b':', b'b', b'o', b't', b':'])?;
    let bot_end = key_name_field(bytes, bot_start, bot.as_bytes())?;
    let separator: &[u8] = &[b':'];
    let next = key_name_field(bytes, bot_end, separator);
    proof! {
        assert(separator@ =~= seq![58u8]);
        assert(bot_end as int == 8 + bot.spec_bytes().len() as int);
    }
    let role_start = next?;
    if let Some(offset) = key_name_field(bytes, role_start, &[b'a', b'g', b'e', b'n', b't', b':']) {
        bounded_generation(bytes, offset, generation)?;
        return key_role("agent");
    }
    let offset = key_name_field(bytes, role_start, &[b'r', b'o', b'u', b't', b'e', b':'])?;
    bounded_generation(bytes, offset, generation)?;
    key_role("route")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RouteCredential<'a> {
    Connection,
    Retained(&'a str),
    Conflict,
    Missing,
}

// Rule — Only an active key with a canonical name for this Bot and a retained generation is a custody candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(candidate => ensures key_list_candidate_rule(active, bot, generation, name, candidate)))]
pub fn key_list_candidate(active: bool, bot: &str, generation: u64, name: &str) -> bool {
    active && parse_bot_key_name(bot, generation, name).is_some()
}

// Rule — A connection supplies no retained relay credential, while a relay must have its key ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures route_credential_rule(connection, id, has_hash, result)))]
pub fn select_route_credential(
    connection: bool,
    id: Option<&str>,
    has_hash: bool,
) -> RouteCredential<'_> {
    if connection {
        if id.is_some() || has_hash {
            RouteCredential::Conflict
        } else {
            RouteCredential::Connection
        }
    } else {
        match id {
            Some(id) => RouteCredential::Retained(id),
            None => RouteCredential::Missing,
        }
    }
}

// Rule — Select every active key with the Bot's exact retained name in inventory order.
#[cfg_attr(verus_keep_ghost, verus_spec(positions =>
    ensures key_candidate_positions_rule(keys@, bot, generation, positions@),
))]
pub fn key_candidate_positions(keys: &[(bool, &str)], bot: &str, generation: u64) -> Vec<usize> {
    let mut retained = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            retained@ == key_candidate_positions_prefix(keys@, bot, generation, index as nat),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        if key_list_candidate(keys[index].0, bot, generation, keys[index].1) {
            retained.push(index);
        }
        index += 1;
    }
    retained
}
