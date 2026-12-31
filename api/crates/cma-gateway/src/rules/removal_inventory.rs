//! Confirmation of provider removals.

use super::{
    provider_inventory::complete_provider_inventory,
    provider_observation::{route_deletion_plan, Route},
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("removal_inventory_spec.rs");

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryOwner<'a> {
    Person(&'a str),
    Organization(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryEndpoint {
    Keys,
    Routes,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InventoryRequest<'a> {
    pub path: &'static str,
    pub organization: Option<&'a str>,
    pub owner: InventoryOwner<'a>,
}

/// An explicit organization selects that organization. A personal list is scoped
/// by the credential used for the GET.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_request_rule(endpoint, expected, credential_subject, result)))]
pub fn inventory_request<'a>(
    endpoint: InventoryEndpoint,
    expected: InventoryOwner<'a>,
    credential_subject: &'a str,
) -> InventoryRequest<'a> {
    let path = match endpoint {
        InventoryEndpoint::Keys => "/api/v1/api-keys",
        InventoryEndpoint::Routes => "/api/v1/channel-conversations",
    };
    match expected {
        InventoryOwner::Person(_) => InventoryRequest {
            path,
            organization: None,
            owner: InventoryOwner::Person(credential_subject),
        },
        InventoryOwner::Organization(organization) => InventoryRequest {
            path,
            organization: Some(organization),
            owner: InventoryOwner::Organization(organization),
        },
    }
}

/// Match the owner to the query parameters on the prepared GET.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures inventory_scope_rule(owner, first, extra, matches)))]
pub fn inventory_scope_matches(
    owner: InventoryOwner<'_>,
    first: Option<(&str, &str)>,
    extra: bool,
) -> bool {
    if extra {
        return false;
    }
    match (owner, first) {
        (InventoryOwner::Person(_), None) => true,
        (InventoryOwner::Organization(owner), Some((field, subject))) => {
            field == "org_id" && subject == owner
        }
        _ => false,
    }
}

/// Accept a response URL only when it equals the actual prepared request URL.
#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures inventory_response_rule(requested, received, matches)))]
pub fn inventory_response_matches(requested: &str, received: &str) -> bool {
    requested == received
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RemovalInventory<'a> {
    pub owner: InventoryOwner<'a>,
    pub total: u64,
    pub ids: &'a [&'a str],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RemovalDecision {
    Complete,
    Pending,
    Unanswered,
}

// Rule — A successful response confirms removal. A 404 requires the exact owner and ID to be checked in a complete inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_result_rule(status, expected, id, observation, result)))]
pub fn removal_decision(
    status: Option<u16>,
    expected: InventoryOwner<'_>,
    id: &str,
    observation: Option<RemovalInventory<'_>>,
) -> RemovalDecision {
    match status {
        Some(200..=299) => return RemovalDecision::Complete,
        Some(404) | None => {}
        Some(_) => return RemovalDecision::Unanswered,
    }
    let Some(inventory) = observation else {
        return RemovalDecision::Pending;
    };
    let owner_matches = match (expected, inventory.owner) {
        (InventoryOwner::Person(expected), InventoryOwner::Person(actual))
        | (InventoryOwner::Organization(expected), InventoryOwner::Organization(actual)) => {
            expected == actual
        }
        _ => false,
    };
    if !owner_matches || !complete_provider_inventory(inventory.total, inventory.ids) {
        return RemovalDecision::Pending;
    }

    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= inventory.ids.len(),
            forall |i: int| 0 <= i < index ==> inventory.ids@[i]@ != id@,
        ensures index <= inventory.ids.len(),
            forall |i: int| 0 <= i < index ==> inventory.ids@[i]@ != id@,
            index < inventory.ids.len() ==> inventory.ids@[index as int]@ == id@,
        decreases inventory.ids.len() - index
    ))]
    while index < inventory.ids.len() {
        if inventory.ids[index] == id {
            break;
        }
        index += 1;
    }
    if index == inventory.ids.len() {
        RemovalDecision::Complete
    } else {
        RemovalDecision::Pending
    }
}

/// Confirm an individual route or the entire selected cleanup set.
#[cfg_attr(verus_keep_ghost, verus_spec(complete => ensures route_removal_set_rule(target, routes@, bot, remaining_keys, complete)))]
pub fn route_removal_set_complete(
    target: RemovalDecision,
    routes: &[Route],
    bot: &str,
    remaining_keys: Option<&[String]>,
) -> bool {
    if !matches!(target, RemovalDecision::Complete) {
        return false;
    }
    let Some(keys) = remaining_keys else {
        return true;
    };
    match route_deletion_plan(routes, bot, keys) {
        Some(selected) => selected.is_empty(),
        None => false,
    }
}
