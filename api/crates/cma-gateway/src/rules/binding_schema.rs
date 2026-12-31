//! Select the binding startup findings from observed index metadata.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("binding_schema_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures legacy_binding_index_rule(collection, name, legacy_name, key, result),
))]
pub fn legacy_binding_index(
    collection: &str,
    name: Option<&str>,
    legacy_name: &str,
    key: Option<(usize, i32)>,
) -> bool {
    collection == "binding_conversations"
        && (matches!(name, Some(name) if name == legacy_name) || key == Some((1, 1)))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingIndexObservation {
    Present,
    Missing,
    Drift,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingIndexAction<'a> {
    Observe(Option<&'a str>),
    MissingUnique,
    MissingQuery,
    Mismatch,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures binding_index_action_rule(observed, unique, name, result),
))]
pub fn binding_index_action(
    observed: BindingIndexObservation,
    unique: bool,
    name: Option<&str>,
) -> BindingIndexAction<'_> {
    match observed {
        BindingIndexObservation::Present => BindingIndexAction::Observe(name),
        BindingIndexObservation::Missing if unique => BindingIndexAction::MissingUnique,
        BindingIndexObservation::Missing => BindingIndexAction::MissingQuery,
        BindingIndexObservation::Drift => BindingIndexAction::Mismatch,
    }
}
