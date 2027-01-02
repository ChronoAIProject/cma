//! Exact references to immutable profiles.

pub mod sandbox;
pub use sandbox::ModelAccess;

use cma_types::{AgentProfileId, SandboxProfileId, WorkspaceProfileId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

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
