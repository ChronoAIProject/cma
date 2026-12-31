//! Exact references to immutable profiles.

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
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl<I: serde::Serialize> serde::Serialize for ProfileRef<I> { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de, I: serde::Deserialize<'de>> serde::Deserialize<'de> for ProfileRef<I> { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
