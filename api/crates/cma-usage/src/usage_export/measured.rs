//! Retained measured-usage records and their event and inventory formats.

pub mod bridge;
pub mod completeness_rebuild;
pub mod contribution_bindings;
pub mod contributions;
pub mod delivery_index;
pub mod discovery;
pub mod freeze;
pub mod input;
pub mod keys;
pub mod lease;
pub mod payload;
pub mod preparation;
pub mod publication_state;
pub mod records;
pub mod repair;
pub mod replay;
pub mod residual;
pub mod resource;
pub mod statement;
pub mod timeline;

use super::EvidenceError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeasuredFormatError {
    Corrupt,
    Unavailable,
    Record(EvidenceError),
}

impl From<EvidenceError> for MeasuredFormatError {
    fn from(error: EvidenceError) -> Self {
        Self::Record(error)
    }
}
