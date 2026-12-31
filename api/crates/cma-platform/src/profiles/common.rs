use std::borrow::Cow;

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::ids::{AgentProfileId, SandboxProfileId, WorkspaceProfileId};
pub use crate::rules::MAX_PROFILE_NAME_BYTES;
use crate::rules::{profile_metadata_refusal, ProfileMetadataRefusal};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ProfileVisibility {
    Private,
    Public,
}

impl ProfileVisibility {
    // formal: no decision — Return the wire tag of the original visibility variant.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileRef<I> {
    pub id: I,
    pub revision: u32,
}

impl<I> ProfileRef<I> {
    // formal: no decision — Store the supplied profile ID and revision.
    pub fn new(id: I, revision: u32) -> Self {
        Self { id, revision }
    }
}

pub type AgentProfileRef = ProfileRef<AgentProfileId>;
pub type WorkspaceProfileRef = ProfileRef<WorkspaceProfileId>;
pub type SandboxProfileRef = ProfileRef<SandboxProfileId>;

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
