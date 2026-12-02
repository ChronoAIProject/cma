//! Wire identities and evidence shared by resource execution participants.

mod identity;
pub mod sender;
pub use identity::*;

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024;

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

pub fn version(value: u32) -> ProtocolResult<()> {
    if value == PROTOCOL_VERSION {
        Ok(())
    } else {
        Err(ProtocolError::Unsupported)
    }
}

pub fn decode_message<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> ProtocolResult<T> {
    if bytes.len() > MAX_MESSAGE_BYTES {
        return Err(ProtocolError::Capacity);
    }
    serde_json::from_slice(bytes).map_err(|_| ProtocolError::InvalidIdentity)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RevocationKeyV1 {
    pub operation_id: Digest,
    pub family: GrantFamilyKey,
    pub watermark: Generation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectJournalV1 {
    pub high_water: u64,
    pub digest: Digest,
    pub unresolved_count: u32,
}

impl EffectJournalV1 {
    pub fn validate(&self) -> ProtocolResult<()> {
        if self.high_water > i64::MAX as u64 || u64::from(self.unresolved_count) > self.high_water {
            return Err(ProtocolError::EvidenceMismatch);
        }
        Ok(())
    }
}
