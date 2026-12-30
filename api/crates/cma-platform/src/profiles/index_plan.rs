//! Collection names and index sets for profile storage.

use mongodb::IndexModel;

use super::indexes::{profile_indexes, revision_indexes};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("index_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AGENT_PROFILES: &str = "agent_profiles";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const AGENT_PROFILE_REVISIONS: &str = "agent_profile_revisions";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORKSPACE_PROFILES: &str = "workspace_profiles";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const WORKSPACE_PROFILE_REVISIONS: &str = "workspace_profile_revisions";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SANDBOX_PROFILES: &str = "sandbox_profiles";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SANDBOX_PROFILE_REVISIONS: &str = "sandbox_profile_revisions";

/// The two index layouts used by a profile store.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ProfileIndexKind {
    Aggregate,
    Revision,
}

/// Startup provisions the aggregate and its immutable revisions together, in kind order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures profile_index_inventory_rule(result@)))]
pub fn profile_index_targets() -> [(&'static str, ProfileIndexKind); 6] {
    use ProfileIndexKind::{Aggregate, Revision};

    [
        (AGENT_PROFILES, Aggregate),
        (AGENT_PROFILE_REVISIONS, Revision),
        (WORKSPACE_PROFILES, Aggregate),
        (WORKSPACE_PROFILE_REVISIONS, Revision),
        (SANDBOX_PROFILES, Aggregate),
        (SANDBOX_PROFILE_REVISIONS, Revision),
    ]
}

/// Returns the collection and index sets in startup order.
// formal: core — Build the MongoDB index models for each verified collection role. | profiles::index_plan::profile_index_targets
pub fn profile_collection_indexes() -> [(&'static str, Vec<IndexModel>); 6] {
    profile_index_targets().map(|(name, kind)| {
        let indexes = match kind {
            ProfileIndexKind::Aggregate => profile_indexes(name),
            ProfileIndexKind::Revision => revision_indexes(name),
        };
        (name, indexes)
    })
}
