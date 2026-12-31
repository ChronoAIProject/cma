use super::{ProfileError, ProfileVisibility};
use crate::rules::require_internal_profile_privacy;

pub use cma_sandbox_domain::profiles::validation::{validate_command, validate_workspace_name};

// formal: core — Project the two visibility alternatives and return the typed profile refusal. | rules::require_internal_profile_privacy
pub(super) fn validate_internal_visibility(
    internal: bool,
    visibility: ProfileVisibility,
) -> Result<(), ProfileError> {
    require_internal_profile_privacy(
        internal,
        matches!(visibility, ProfileVisibility::Private),
        ProfileError::new("internal_profile_must_be_private", "visibility"),
    )
}
