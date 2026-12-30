//! Retained measured-usage records and their event and inventory formats.

pub mod keys;
pub mod payload;
pub mod records;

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
