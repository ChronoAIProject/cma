use super::{DocumentError, DocumentSourceReservation};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("source_authority_spec.rs");

pub use crate::rules::MAX_SOURCE_GENERATION;

/// Authority is bound to the incarnation admitted before storage I/O.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSourceFence {
    generation: u64,
    reservation_id: String,
}

impl DocumentSourceFence {
    /// Rule — Construct a fence from the exact valid generation and reservation pair, or refuse malformed input.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fence_construction_result(generation, reservation_id, result)))]
    #[cfg_attr(verus_keep_ghost, allow(unused, verus_impl_method_marker))]
    pub fn new(generation: u64, reservation_id: String) -> Result<Self, DocumentError> {
        let (generation, reservation_id) = crate::rules::source_fence(generation, reservation_id)?;
        Ok(Self {
            generation,
            reservation_id,
        })
    }

    /// Projection — Return the stored generation.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fence_generation_result(self, result)))]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Projection — Borrow the original reservation identity.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fence_reservation_result(self, result)))]
    pub fn reservation_id(&self) -> &str {
        &self.reservation_id
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSourceWrite {
    pub source: DocumentSourceReservation,
    pub fence: Option<DocumentSourceFence>,
}

impl DocumentSourceWrite {
    /// Rule — Use the exact admitted generation when present and the original generation for a legacy write.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_write_result(self, result)))]
    #[allow(clippy::manual_map)] // The verifier checks the exact fence projection.
    pub fn generation(&self) -> u64 {
        let generation = match &self.fence {
            Some(fence) => Some(fence.generation()),
            None => None,
        };
        crate::rules::write_generation(generation)
    }
}
