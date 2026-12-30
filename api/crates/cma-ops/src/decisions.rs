//! Checks between cluster observations, catalog admissions, and expiry effects.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("decisions_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PAGE_SIZE: u32 = 20;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_SCAN_PAGES: usize = 4096;
#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_TOKEN_BYTES: usize = 4096;

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures scan_page_rule(pages, next)))]
pub fn next_scan_page(pages: usize) -> Option<usize> {
    if pages < MAX_SCAN_PAGES {
        Some(pages + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures page_size_rule(entries, allowed)))]
pub fn page_size_allowed(entries: usize) -> bool {
    entries <= PAGE_SIZE as usize
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures token_rule(bytes, has_control, replayed, allowed)))]
pub fn continuation_allowed(bytes: usize, has_control: bool, replayed: bool) -> bool {
    token_length_allowed(bytes) && !has_control && !replayed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_budget_rule(remaining_ns, budget_ns, refusal, result)))]
pub fn require_lease_budget<E>(
    remaining_ns: Option<u128>,
    budget_ns: u128,
    refusal: E,
) -> Result<(), E> {
    match remaining_ns {
        Some(remaining) if remaining > budget_ns => Ok(()),
        _ => Err(refusal),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ExpiryCommand<Provider> {
    Idle,
    MissingProvider,
    Claim { provider: Provider, admit_new: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(command => ensures expiry_command_rule(enabled, provider, command)))]
pub fn expiry_command<Provider>(
    enabled: bool,
    provider: Option<Provider>,
) -> ExpiryCommand<Provider> {
    match provider {
        Some(provider) => ExpiryCommand::Claim {
            provider,
            admit_new: enabled,
        },
        None if enabled => ExpiryCommand::MissingProvider,
        None => ExpiryCommand::Idle,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures token_length_rule(bytes, allowed)))]
pub fn token_length_allowed(bytes: usize) -> bool {
    bytes != 0 && bytes <= MAX_TOKEN_BYTES
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkerRegistration {
    Ready,
    MissingProvider,
    InvalidIncarnation,
}

#[cfg_attr(verus_keep_ghost, verus_spec(registration =>
    ensures worker_registration_rule(enabled, has_provider, blank_deployment, nil_incarnation, registration)
))]
pub fn worker_registration(
    enabled: bool,
    has_provider: bool,
    blank_deployment: bool,
    nil_incarnation: bool,
) -> WorkerRegistration {
    if enabled && !has_provider {
        WorkerRegistration::MissingProvider
    } else if blank_deployment || nil_incarnation {
        WorkerRegistration::InvalidIncarnation
    } else {
        WorkerRegistration::Ready
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures index_batch_rule(entries, allowed)))]
pub fn index_batch_allowed(entries: usize) -> bool {
    entries != 0 && entries <= 64
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures index_name_rule(bytes, has_control, allowed)))]
pub fn index_name_allowed(bytes: usize, has_control: bool) -> bool {
    !has_control && bytes > 0 && bytes <= 128
}

#[cfg_attr(verus_keep_ghost, verus_spec(found => ensures catalog_collection_rule(collections, collection, found)))]
pub fn catalog_scope_contains(collections: &[&str], collection: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= collections.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] collections@[i]@ != collection@,
        decreases collections.len() - index
    ))]
    while index < collections.len() {
        if collections[index] == collection {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures catalog_action_rule(collections, collection, action, allowed)))]
pub fn catalog_action_allowed(collections: &[&str], collection: &str, action: &str) -> bool {
    if collection.is_empty() {
        action == "listCollections"
    } else {
        catalog_scope_contains(collections, collection)
            && (action == "find" || action == "listIndexes")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(scanner => ensures orphan_scan_rule(enabled, available, scanner)))]
pub fn orphan_scan_source<Scanner>(enabled: bool, available: Option<Scanner>) -> Option<Scanner> {
    if enabled {
        available
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures backup_absence_rule(absent, refusal, result)))]
pub fn require_backup_absence<E>(absent: bool, refusal: E) -> Result<(), E> {
    if absent {
        Ok(())
    } else {
        Err(refusal)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(closed => ensures closed_index_cursor_rule(id, closed)))]
pub fn closed_index_cursor(id: i64) -> bool {
    id == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures complete_index_rule(second_match, sparse, hidden, unique_valid, unknown_field, allowed)))]
pub fn complete_index_options(
    second_match: bool,
    sparse: Option<bool>,
    hidden: Option<bool>,
    unique_valid: bool,
    unknown_field: bool,
) -> bool {
    !second_match
        && sparse == Some(false)
        && hidden == Some(false)
        && unique_valid
        && !unknown_field
}

#[cfg_attr(verus_keep_ghost, verus_spec(unique => ensures orphan_identity_rule(prior, current, unique)))]
pub fn orphan_identity_is_new(prior: bool, current: bool) -> bool {
    !(prior || current)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CatalogGrantActions {
    pub first: &'static str,
    pub second: Option<&'static str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(actions => ensures catalog_grant_rule(collection, actions)))]
pub fn catalog_grant_actions(collection: bool) -> CatalogGrantActions {
    if collection {
        CatalogGrantActions {
            first: "find",
            second: Some("listIndexes"),
        }
    } else {
        CatalogGrantActions {
            first: "listCollections",
            second: None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures index_field_rule(field, allowed)))]
pub fn index_field_allowed(field: &str) -> bool {
    field == "v"
        || field == "ns"
        || field == "name"
        || field == "key"
        || field == "unique"
        || field == "sparse"
        || field == "hidden"
        || field == "background"
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryErrorKind {
    Conflict,
    Invalid,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(reset => ensures inventory_reset_rule(kind, reset)))]
pub fn restart_inventory(kind: InventoryErrorKind) -> bool {
    matches!(
        kind,
        InventoryErrorKind::Conflict | InventoryErrorKind::Invalid
    )
}
