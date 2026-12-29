use super::{valid_digest, DocumentError, DocumentSourceReservation};

pub use crate::rules::MAX_SOURCE_GENERATION;

/// Authority is bound to the incarnation admitted before storage I/O.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSourceFence {
    generation: u64,
    reservation_id: String,
}

impl DocumentSourceFence {
    // formal: blocked — Check generation and reservation identity before constructing a source fence.
    pub fn new(generation: u64, reservation_id: String) -> Result<Self, DocumentError> {
        if !crate::rules::valid_generation(generation) || !valid_digest(&reservation_id) {
            return Err(DocumentError::Corrupt);
        }
        Ok(Self {
            generation,
            reservation_id,
        })
    }

    // formal: no decision — Return the stored generation.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    // formal: no decision — Return the stored reservation identity.
    pub fn reservation_id(&self) -> &str {
        &self.reservation_id
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSourceWrite {
    pub source: DocumentSourceReservation,
    pub fence: Option<DocumentSourceFence>,
}

impl DocumentSourceWrite {
    // formal: core — Supply the optional fence generation. | rules::write_generation
    pub fn generation(&self) -> u64 {
        crate::rules::write_generation(self.fence.as_ref().map(DocumentSourceFence::generation))
    }
}
