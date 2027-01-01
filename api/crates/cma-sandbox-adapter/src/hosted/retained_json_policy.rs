//! Bound retained JSON allocation before parsing or retaining a tree.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retained_json_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_json_payload_rule(bytes, result)))]
pub fn retained_json_payload_allowed(bytes: usize) -> bool {
    bytes <= 4 * 1024 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_json_scratch_rule(bytes, result)))]
pub fn retained_json_scratch(bytes: usize) -> Option<usize> {
    bytes.checked_mul(3)?.checked_add(1024)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_json_string_rule(bytes, result)))]
pub fn retained_json_string(bytes: usize) -> Option<usize> {
    bytes.checked_mul(2)?.checked_add(1024)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_json_tree_rule(bytes, nodes, result)))]
pub fn retained_json_tree(bytes: usize, nodes: usize) -> Option<usize> {
    retained_json_string(bytes)?.checked_add(retained_json_nodes(nodes)?)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_json_nodes_rule(nodes, result)))]
pub fn retained_json_nodes(nodes: usize) -> Option<usize> {
    nodes.checked_mul(1024)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_json_sharing_rule(legacy, result)))]
pub fn retained_json_shareable(legacy: bool) -> bool {
    !legacy
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_json_visible_rule(selected, root, field, null, result)))]
pub fn retained_json_visible<'a, T>(selected: bool, root: &'a T, field: Option<&'a T>, null: &'a T) -> &'a T {
    if selected {
        field.unwrap_or(null)
    } else {
        root
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum JsonPreparation<R> {
    Admitted(R),
    Legacy,
}

/// Rule — Use the exact storage reservation when it exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_json_preparation_rule(storage, result)))]
pub fn retained_json_preparation<R>(storage: Option<R>) -> JsonPreparation<R> {
    match storage {
        Some(reservation) => JsonPreparation::Admitted(reservation),
        None => JsonPreparation::Legacy,
    }
}
