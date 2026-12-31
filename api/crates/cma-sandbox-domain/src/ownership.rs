//! Agent Manager membership observations and ownership admission rules.

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ownership_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PROTOCOL_VERSION: u32 = 1;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct Member {
    pub instance_id: String,
    pub protocol: u32,
    pub relay_address: String,
    pub expires_at_ms: i64,
    pub draining: bool,
    pub owned_agents: u32,
    pub max_owned_agents: u32,
}

impl Member {
    /// Rule — A member is live only before its recorded expiry.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures member_live_result(self, now_ms, result)))]
    pub fn is_live(&self, now_ms: i64) -> bool {
        self.expires_at_ms > now_ms
    }

    /// Rule — An ownership claim needs a live member on the current protocol with spare capacity and no drain.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures member_claim_result(self, now_ms, result)))]
    pub fn can_claim(&self, now_ms: i64) -> bool {
        self.is_live(now_ms)
            && !self.draining
            && self.protocol == PROTOCOL_VERSION
            && self.owned_agents < self.max_owned_agents
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Membership {
    /// Store time, not the caller's wall clock. Expiry never depends on TTL cleanup.
    pub now_ms: i64,
    pub members: Vec<Member>,
}

impl Membership {
    /// Never split one deployment into independent ownership protocol partitions.
    /// Rule — Refuse the entire observation if any live member uses a different protocol, including a draining member.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures compatible_membership_result(self, result)))]
    pub fn require_compatible(&self) -> Result<(), OwnershipError> {
        let mut index = 0;
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index <= self.members@.len(),
                forall|i: int| 0 <= i < index ==> compatible_member(#[trigger] self.members@[i], self.now_ms),
            decreases self.members@.len() - index,
        ))]
        while index < self.members.len() {
            let member = &self.members[index];
            if member.is_live(self.now_ms) && member.protocol != PROTOCOL_VERSION {
                return Err(OwnershipError::IncompatibleProtocol);
            }
            index += 1;
        }
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum OwnershipError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Agent transport ownership is no longer current")
    )]
    Stale,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Agent Manager ownership protocol is incompatible")
    )]
    IncompatibleProtocol,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Agent Manager ownership record is invalid: {0}")
    )]
    Invalid(String),
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Agent Manager ownership store is unavailable: {0}")
    )]
    Unavailable(String),
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for Member { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for Member { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::fmt::Display for OwnershipError { fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { loop {} } }
#[cfg(verus_keep_ghost)]
impl std::error::Error for OwnershipError {}
