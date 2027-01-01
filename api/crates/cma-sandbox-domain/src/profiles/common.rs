use std::borrow::Cow;

use cma_types::{AgentProfileId, SandboxProfileId, WorkspaceProfileId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("visibility_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ProfileVisibility {
    Private,
    Public,
}

impl ProfileVisibility {
    #[cfg_attr(verus_keep_ghost, verus_spec(tag => ensures profile_visibility_tag(self, tag)))]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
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

    // formal: no decision — Name the variable in the fixed refusal.
    pub fn environment_secret(name: &str) -> Self {
        Self {
            code: "secret_like_environment_value",
            field: Cow::Owned(format!("environment_variables.{name}")),
        }
    }
}
