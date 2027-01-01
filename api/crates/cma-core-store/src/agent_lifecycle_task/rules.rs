//! Decide what the admitted behavior of a lifecycle operation allows.

#[allow(unused_imports)]
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How an operation was admitted. A replay keeps it.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum LifecycleBehavior {
    #[default]
    Legacy,
    PromptRepository,
    /// This admission cannot allocate before verifying the GitHub connection.
    ManagedRepository,
    /// Generic URL-only source admission. The durable pin chooses the source mode.
    RepositoryChoice,
    PublicRepository,
}

/// Rule — Every admission except the legacy one prepares its repository through a Profile.
#[cfg_attr(verus_keep_ghost, verus_spec(uses => ensures repository_profile_rule(behavior, uses)))]
pub fn uses_repository_profile(behavior: LifecycleBehavior) -> bool {
    matches!(
        behavior,
        LifecycleBehavior::PromptRepository
            | LifecycleBehavior::ManagedRepository
            | LifecycleBehavior::RepositoryChoice
            | LifecycleBehavior::PublicRepository
    )
}
