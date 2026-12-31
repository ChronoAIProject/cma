//! The query decision used by the retired Image Manager capability route.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("image_manager_retirement_rules_spec.rs");

/// Refuse the exact legacy edge probe.
#[cfg_attr(verus_keep_ghost, verus_spec(refused => ensures retired_image_edge_rule(query, refused)))]
pub fn retired_image_edge_probe(query: Option<&str>) -> bool {
    match query {
        Some(query) => query == "edge",
        None => false,
    }
}
