//! Confirmation of provider removals.

use super::provider_inventory::complete_provider_inventory;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("removal_inventory_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryOwner<'a> {
    Person(&'a str),
    Organization(&'a str),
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
