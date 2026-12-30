//! Collection names and index sets for profile storage.

use mongodb::IndexModel;

use cma_platform::profiles::indexes::{profile_indexes, revision_indexes};

pub const AGENT_PROFILES: &str = "agent_profiles";
pub const AGENT_PROFILE_REVISIONS: &str = "agent_profile_revisions";
pub const WORKSPACE_PROFILES: &str = "workspace_profiles";
pub const WORKSPACE_PROFILE_REVISIONS: &str = "workspace_profile_revisions";
pub const SANDBOX_PROFILES: &str = "sandbox_profiles";
pub const SANDBOX_PROFILE_REVISIONS: &str = "sandbox_profile_revisions";

/// Returns the collection and index sets in startup order.
pub fn profile_collection_indexes() -> [(&'static str, Vec<IndexModel>); 6] {
    [
        (AGENT_PROFILES, profile_indexes(AGENT_PROFILES)),
        (
            AGENT_PROFILE_REVISIONS,
            revision_indexes(AGENT_PROFILE_REVISIONS),
        ),
        (WORKSPACE_PROFILES, profile_indexes(WORKSPACE_PROFILES)),
        (
            WORKSPACE_PROFILE_REVISIONS,
            revision_indexes(WORKSPACE_PROFILE_REVISIONS),
        ),
        (SANDBOX_PROFILES, profile_indexes(SANDBOX_PROFILES)),
        (
            SANDBOX_PROFILE_REVISIONS,
            revision_indexes(SANDBOX_PROFILE_REVISIONS),
        ),
    ]
}

#[cfg(test)]
#[path = "index_plan_tests.rs"]
mod tests;
