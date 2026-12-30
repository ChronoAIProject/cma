pub use cma_sandbox_domain::profiles::common::{
    AgentProfileRef, ProfileError, ProfileVisibility, SandboxProfileRef, WorkspaceProfileRef,
};
pub use crate::rules::MAX_PROFILE_NAME_BYTES;
use crate::rules::{profile_metadata_refusal, ProfileMetadataRefusal};

// Open proof — Bind Rust Unicode trim and UTF-8 byte lengths to the rule and project the refusal to ProfileError.
pub fn validate_metadata(name: &str, description: &str) -> Result<(), ProfileError> {
    match profile_metadata_refusal(name.trim().is_empty(), name.len(), description.len()) {
        Some(ProfileMetadataRefusal::Name) => Err(ProfileError::new("invalid_name", "name")),
        Some(ProfileMetadataRefusal::Description) => {
            Err(ProfileError::new("description_too_long", "description"))
        }
        None => Ok(()),
    }
}
