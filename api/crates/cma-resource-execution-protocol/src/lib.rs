#![cfg_attr(verus_keep_ghost, feature(proc_macro_hygiene))]

//! Wire identities and evidence shared by resource execution participants.

#[cfg(verus_keep_ghost)]
include!("lib_spec.rs");

mod effect_journal;
mod identity;
mod rules;
pub mod sender;
pub use identity::*;

use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("version_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const PROTOCOL_VERSION: u32 = 1;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ProtocolError {
    #[error("resource execution protocol is unsupported")]
    Unsupported,
    #[error("invalid resource execution identity")]
    InvalidIdentity,
    #[error("resource execution audience does not match")]
    AudienceMismatch,
    #[error("resource execution evidence does not match")]
    EvidenceMismatch,
    #[error("resource execution lease expired")]
    Expired,
    #[error("resource execution capacity reached")]
    Capacity,
    #[error("resource execution outcome is unknown")]
    Unknown,
    #[error("resource execution transport is unavailable")]
    Unavailable,
}

pub type ProtocolResult<T> = Result<T, ProtocolError>;

// Rule — Accept exactly the supported protocol version.
#[cfg_attr(verus_keep_ghost, verus_spec(r => ensures version_result(value, r)))]
pub fn version(value: u32) -> ProtocolResult<()> {
    if value == PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(ProtocolError::Unsupported)
    }
}

// formal: core — Supply Serde JSON decoding to the bounded decoder. The proof covers the size check and result mapping given the decoder outcome. | rules::decode_bounded
pub fn decode_message<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> ProtocolResult<T> {
    rules::decode_bounded(bytes.len(), || serde_json::from_slice(bytes))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct RevocationKeyV1 {
    pub operation_id: Digest,
    pub family: GrantFamilyKey,
    pub watermark: Generation,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct EffectJournalV1 {
    pub high_water: u64,
    pub digest: Digest,
    pub unresolved_count: u32,
}

impl EffectJournalV1 {
    // Rule — Reject a high-water mark above the signed ceiling, then reject a count above the mark.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_journal::effect_journal_validation(self, result)))]
    pub fn validate(&self) -> ProtocolResult<()> {
        effect_journal::validate_effect_journal(
            self.high_water,
            self.unresolved_count,
            ProtocolError::EvidenceMismatch,
        )
    }
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for RevocationKeyV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for RevocationKeyV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for EffectJournalV1 { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for EffectJournalV1 { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
