//! The task that an Agent lifecycle operation was admitted with.

use layer2_core::sandbox::InitialServiceConnection;
use serde::{Deserialize, Serialize};

#[doc(hidden)]
pub mod rules;
pub use rules::LifecycleBehavior;

impl LifecycleBehavior {
    // formal: core — Pass the admitted behavior. | none | The rule decides. | agent_lifecycle_task::rules::uses_repository_profile
    pub fn uses_repository_profile(self) -> bool {
        rules::uses_repository_profile(self)
    }
}

/// The public source that an operation has pinned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicRepositoryPin {
    pub url: String,
    pub commit: String,
}

/// The connected source that an operation has pinned for its owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepositoryAccessPin {
    pub owner: String,
    pub repository: String,
    pub commit: String,
    pub runtime_image: String,
    pub connection: InitialServiceConnection,
}
