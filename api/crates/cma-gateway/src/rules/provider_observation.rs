//! Validate the retained ownership fields of decoded provider observations.
use super::transport::{exact_provider_route, provider_bot_matches};
#[allow(
    unused_imports,
    reason = "Verus reads the wire fields without their Serde implementations"
)]
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_observation_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct ChannelBot {
    pub id: String,
    pub user_id: String,
    pub platform: String,
    pub platform_bot_username: String,
    pub is_active: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct Route {
    pub id: String,
    pub channel_bot_id: Option<String>,
    pub platform: String,
    pub agent_api_key_id: String,
    pub platform_conversation_id: String,
    pub default_agent: bool,
    pub is_active: bool,
}

// Rule — The active provider Bot must have the requested Bot ID and owner on a supported platform.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_bot_rule(observed, bot_id, owner_id, result)))]
pub fn matches_bot(observed: &ChannelBot, bot_id: &str, owner_id: &str) -> bool {
    provider_bot_matches(
        bot_id,
        owner_id,
        observed.id.as_str(),
        observed.user_id.as_str(),
        observed.is_active,
        observed.platform.as_str(),
    )
}

// Rule — The observed route must select the original Bot and one held key as the default for all conversations.
#[allow(
    clippy::manual_map,
    reason = "Verus checks the optional String projection directly"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures observed_route_rule(route, bot_id, held@, result)))]
pub fn matches_route(route: &Route, bot_id: &str, held: &[String]) -> bool {
    let observed_bot = match &route.channel_bot_id {
        Some(id) => Some(id.as_str()),
        None => None,
    };
    exact_provider_route(
        bot_id,
        observed_bot,
        route.platform.as_str(),
        holds_key(held, route.agent_api_key_id.as_str()),
        route.platform_conversation_id.as_str(),
        route.default_agent,
    )
}

// Rule — The held-key list must contain the exact observed key identifier.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == held_key(keys@, requested)))]
pub fn holds_key(keys: &[String], requested: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            forall |i: int| 0 <= i < index ==> keys@[i]@ != requested@,
        decreases keys.len() - index
    ))]
    while index < keys.len() {
        if keys[index].as_str() == requested {
            return true;
        }
        index += 1;
    }
    false
}

// Rule — An existing active route for this provider Bot blocks a new route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_route_exists_rule(routes@, bot, result)))]
pub fn has_active_route(routes: &[Route], bot: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= routes.len(),
            forall |i: int| 0 <= i < index ==> !active_for_bot(routes@[i], bot),
        decreases routes.len() - index
    ))]
    while index < routes.len() {
        let route = &routes[index];
        let same_bot = match &route.channel_bot_id {
            Some(id) => id.as_str() == bot,
            None => false,
        };
        if route.is_active && same_bot {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RouteKeyUpdate {
    Missing,
    Conflict,
    Allowed,
}

// Rule — A route key may change only after the requested row matches the Bot's routing authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures route_key_update_rule(routes@, requested, bot, owned@, result)))]
pub fn route_key_update(
    routes: &[Route],
    requested: &str,
    bot: &str,
    owned: &[String],
) -> RouteKeyUpdate {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= routes.len(),
            forall |i: int| 0 <= i < index ==> routes@[i].id@ != requested@,
        decreases routes.len() - index
    ))]
    while index < routes.len() {
        let route = &routes[index];
        if route.id.as_str() == requested {
            return if matches_route(route, bot, owned) {
                RouteKeyUpdate::Allowed
            } else {
                RouteKeyUpdate::Conflict
            };
        }
        index += 1;
    }
    RouteKeyUpdate::Missing
}

// Rule — A provider route holds its exact key identifier in every route state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures route_key_in_use_rule(routes@, key, result)))]
pub fn route_key_in_use(routes: &[Route], key: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= routes.len(),
            forall |i: int| 0 <= i < index ==> routes@[i].agent_api_key_id@ != key@,
        decreases routes.len() - index
    ))]
    while index < routes.len() {
        if routes[index].agent_api_key_id.as_str() == key {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ActiveRoute {
    Retained(usize),
    Absent,
    Foreign,
    Invalid,
    Inactive,
}

// Rule — Refuse the earliest conflicting or unusable row in inventory order. Otherwise select the retained route or report absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_route_rule(routes@, expected, bot, owned@, result)))]
pub fn active_route(routes: &[Route], expected: &str, bot: &str, owned: &[String]) -> ActiveRoute {
    let mut selected: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= routes.len(),
            forall |i: int| 0 <= i < index ==> route_refusal(routes@[i], expected, bot, owned@).is_none(),
            last_matching_route(routes@, index as int, expected, selected),
        decreases routes.len() - index
    ))]
    while index < routes.len() {
        let route = &routes[index];
        if route.id.as_str() == expected {
            if !matches_route(route, bot, owned) {
                return ActiveRoute::Invalid;
            }
            if !route.is_active {
                return ActiveRoute::Inactive;
            }
            selected = Some(index);
        } else if holds_key(owned, route.agent_api_key_id.as_str())
            || match &route.channel_bot_id {
                Some(id) => id.as_str() == bot,
                None => false,
            }
        {
            return ActiveRoute::Foreign;
        }
        index += 1;
    }
    match selected {
        Some(index) => ActiveRoute::Retained(index),
        None => ActiveRoute::Absent,
    }
}

// Rule — Plan deletion of every route using a held key in provider order. Refuse all deletion when any such route conflicts with the Bot's routing authority.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures route_deletion_rule(routes@, bot, owned@, result)))]
pub fn route_deletion_plan(routes: &[Route], bot: &str, owned: &[String]) -> Option<Vec<usize>> {
    let mut selected = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= routes.len(),
            selected@ == held_route_indices(routes@, owned@, index as nat),
            forall |i: int| 0 <= i < index && route_uses_held_key(routes@[i], owned@)
                ==> observed_route_rule(&routes@[i], bot, owned@, true),
        decreases routes.len() - index
    ))]
    while index < routes.len() {
        let route = &routes[index];
        if holds_key(owned, route.agent_api_key_id.as_str()) {
            if !matches_route(route, bot, owned) {
                return None;
            }
            selected.push(index);
        }
        index += 1;
    }
    Some(selected)
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ChannelBot { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ChannelBot { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Route { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Route { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
