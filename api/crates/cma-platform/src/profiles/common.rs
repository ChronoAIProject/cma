use std::borrow::Cow;

use serde::{Deserialize, Serialize};

pub use crate::rules::MAX_PROFILE_NAME_BYTES;
use crate::rules::{profile_metadata_refusal, ProfileMetadataRefusal};
pub use cma_sandbox_domain::profiles::{
    AgentProfileRef, ProfileRef, SandboxProfileRef, WorkspaceProfileRef,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileVisibility {
    Private,
    Public,
}

impl ProfileVisibility {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {field}")]
pub struct ProfileError {
    pub code: &'static str,
    pub field: Cow<'static, str>,
}

impl ProfileError {
    // formal: no decision — Store the supplied error code and borrowed field name.
    pub const fn new(code: &'static str, field: &'static str) -> Self {
        Self {
            code,
            field: Cow::Borrowed(field),
        }
    }

    pub fn environment_secret(name: &str) -> Self {
        Self {
            code: "secret_like_environment_value",
            field: Cow::Owned(format!("environment_variables.{name}")),
        }
    }
}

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
