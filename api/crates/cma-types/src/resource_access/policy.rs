use super::{ResourceOwner, SharingIsolation};
use crate::{AgentId, SandboxId};
use serde::{Deserialize, Serialize};
use std::time::SystemTime;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum ResourceCapability {
    ViewDetails,
    ViewHistory,
    /// Owner-approved immutable Agent exports; never a runtime filesystem grant.
    ViewArtifacts,
    ViewFiles,
    Interact,
    ResolveApproval,
    OperateAgent,
    ManageSandbox,
    ManageBridge,
    ManageSharing,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub enum AccessPurpose<Time = SystemTime> {
    Read,
    /// Every mutation/retry must start a new check. A previous admission or
    /// cached read observation is insufficient for a deferred effect.
    Mutation {
        started_at: Time,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceScope {
    pub sandbox_id: SandboxId,
    pub agent_id: Option<AgentId>,
    pub owner: ResourceOwner,
    pub sharing_isolation: SharingIsolation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum AccessError {
    #[cfg_attr(not(verus_keep_ghost), error("resource not found"))]
    NotFound,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("this visible resource does not permit the requested operation")
    )]
    Forbidden,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("current organization authorization is required")
    )]
    RevalidationRequired,
    #[cfg_attr(
        not(verus_keep_ghost),
        error(
            "interactive Agent sharing requires independent isolation or a compatible whole-Sandbox grant"
        )
    )]
    UnsafeInteractiveShare,
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for ResourceCapability { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for ResourceCapability { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for AccessError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for AccessError {}
