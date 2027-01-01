//! Provider-neutral runtime inventory snapshots.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use cma_types::{nonblank, CoreError, StoreError};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_spec.rs");

/// Provider lifecycle state visible to reconciliation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum RuntimeStatus {
    Starting,
    Ready,
    Unavailable,
}

/// One provider runtime without assumptions about its owning aggregate.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RuntimeEntry {
    pub runtime_id: String,
    pub generation: u64,
    pub owner_reference: Option<String>,
    pub status: RuntimeStatus,
}

impl RuntimeEntry {
    // formal: core — Refuse an entry that the rule does not accept. | inventory::runtime_entry_valid
    pub fn validate(&self) -> Result<(), CoreError> {
        if !runtime_entry_valid(self) {
            return Err(InventoryRefusal::Entry.into());
        }
        Ok(())
    }
}

/// One complete provider inventory observation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderInventory {
    pub observed_at: String,
    pub runtimes: Vec<RuntimeEntry>,
}

impl ProviderInventory {
    // formal: core — Report the first refusal of the whole snapshot. | inventory::inventory_refusal
    pub fn validate(&self) -> Result<(), CoreError> {
        inventory_refusal(&self.observed_at, &self.runtimes)
            .map_or(Ok(()), |refusal| Err(refusal.into()))
    }
}

/// Why a snapshot of the provider is refused.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryRefusal {
    Time,
    Entry,
    Repeated,
}

impl From<InventoryRefusal> for CoreError {
    // formal: core — Pass the refusal. | inventory::inventory_error
    fn from(refusal: InventoryRefusal) -> Self {
        inventory_error(refusal)
    }
}

// Rule — A missing time and an incomplete entry are invalid requests, each with its own text. A repeated runtime is an invalid state.
#[cfg_attr(verus_keep_ghost, verus_spec(error => ensures inventory_error_rule(refusal, error)))]
pub fn inventory_error(refusal: InventoryRefusal) -> CoreError {
    match refusal {
        InventoryRefusal::Time => {
            CoreError::InvalidRequest("runtime inventory requires an observation time".to_owned())
        }
        InventoryRefusal::Entry => CoreError::InvalidRequest(
            "runtime inventory entries require an id and positive generation".to_owned(),
        ),
        InventoryRefusal::Repeated => CoreError::InvalidState(
            "runtime inventory repeated an identity and generation".to_owned(),
        ),
    }
}

// Rule — A runtime entry needs an ID with visible text and a positive generation.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_entry_rule(*runtime, valid)))]
pub fn runtime_entry_valid(runtime: &RuntimeEntry) -> bool {
    nonblank(runtime.runtime_id.as_str()) && runtime.generation > 0
}

// Rule — A snapshot names its time, then holds only valid entries, then no runtime twice in the same generation.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures inventory_refusal_rule(observed_at, runtimes@, refusal)))]
pub fn inventory_refusal(observed_at: &str, runtimes: &[RuntimeEntry]) -> Option<InventoryRefusal> {
    if !nonblank(observed_at) {
        return Some(InventoryRefusal::Time);
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= runtimes@.len(),
            has_non_whitespace(observed_at@),
            forall |i: int| 0 <= i < index ==> named_runtime(#[trigger] runtimes@[i]),
        decreases runtimes@.len() - index,
    ))]
    while index < runtimes.len() {
        if !runtime_entry_valid(&runtimes[index]) {
            return Some(InventoryRefusal::Entry);
        }
        index += 1;
    }
    let mut seen: HashSet<String> = HashSet::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(hash_set_inv(&seen));
        assert(seen.deep_view() =~= Set::<Seq<char>>::empty());
    }
    let mut later = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            later <= runtimes@.len(),
            has_non_whitespace(observed_at@),
            forall |i: int| 0 <= i < runtimes@.len() ==> named_runtime(#[trigger] runtimes@[i]),
            forall |i: int, j: int| 0 <= i < j < later ==> !same_runtime(#[trigger] runtimes@[i], #[trigger] runtimes@[j]),
            hash_set_inv(&seen),
            forall |id: Seq<char>| #[trigger] seen.deep_view().contains(id) == listed_runtime_id(runtimes@, later as int, id),
        decreases runtimes@.len() - later,
    ))]
    while later < runtimes.len() {
        let id = runtimes[later].runtime_id.clone();
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof_decl! {
            let ghost before = seen;
            let ghost key = id;
        }
        let first = seen.insert(id);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal(obeys_deep_eq);
            assert(obeys_deep_eq::<String>());
            lemma_hash_set_insert_ensures_if_obeys_deep_eq(&before, &seen, key, first);
        }
        // Only an ID that was already listed can repeat an entry.
        let mut earlier = if first { later } else { 0 };
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |i: int| 0 <= i < earlier implies !same_runtime(#[trigger] runtimes@[i], runtimes@[later as int]) by {
                assert(listed_runtime_id(runtimes@, later as int, runtimes@[i].runtime_id@));
                assert(before.deep_view().contains(runtimes@[i].runtime_id@));
            }
        }
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant
                earlier <= later < runtimes@.len(),
                has_non_whitespace(observed_at@),
                forall |i: int| 0 <= i < runtimes@.len() ==> named_runtime(#[trigger] runtimes@[i]),
                forall |i: int| 0 <= i < earlier ==> !same_runtime(#[trigger] runtimes@[i], runtimes@[later as int]),
            decreases later - earlier,
        ))]
        while earlier < later {
            if runtimes[earlier].generation == runtimes[later].generation
                && runtimes[earlier].runtime_id.as_str() == runtimes[later].runtime_id.as_str()
            {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(same_runtime(runtimes@[earlier as int], runtimes@[later as int]));
                }
                return Some(InventoryRefusal::Repeated);
            }
            earlier += 1;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert forall |id: Seq<char>| #[trigger] seen.deep_view().contains(id)
                == listed_runtime_id(runtimes@, later as int + 1, id) by {
                assert(before.deep_view().contains(id) == listed_runtime_id(runtimes@, later as int, id));
                if listed_runtime_id(runtimes@, later as int, id) {
                    let row = choose |i: int| 0 <= i < later && (#[trigger] runtimes@[i]).runtime_id@ == id;
                    assert(runtimes@[row].runtime_id@ == id);
                }
                assert(runtimes@[later as int].runtime_id@ == key@);
            }
        }
        later += 1;
    }
    None
}

/// Port through which reconciliation obtains a complete provider snapshot.
#[async_trait::async_trait]
pub trait RuntimeInventory: Send + Sync {
    async fn snapshot(&self) -> Result<ProviderInventory, StoreError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry() -> RuntimeEntry {
        RuntimeEntry {
            runtime_id: "runtime-a".into(),
            generation: 1,
            owner_reference: None,
            status: RuntimeStatus::Ready,
        }
    }

    #[test]
    fn rejects_incomplete_and_duplicate_inventory_entries() {
        let mut inventory = ProviderInventory {
            observed_at: "2026-09-05T00:00:00Z".into(),
            runtimes: vec![entry()],
        };
        assert!(inventory.validate().is_ok());
        inventory.runtimes.push(entry());
        assert!(inventory.validate().is_err());
        inventory.runtimes[0].runtime_id.clear();
        assert!(inventory.validate().is_err());
    }
}
