//! Resource authority and directory adapters for the document service.

pub use cma_documents::document_artifacts::*;

#[path = "adapters.rs"]
mod adapters;
pub use adapters::{deliverable_for_agent, DocumentStanding};

#[cfg(any(test, feature = "test-support"))]
#[path = "memory_directory.rs"]
mod memory_directory;

#[cfg(any(test, feature = "test-support"))]
pub mod memory {
    pub use super::memory_directory::{recipient_directory, MemoryRecipientDirectory};
    pub use cma_documents::document_artifacts::memory::*;
}

#[cfg(test)]
#[path = "recipient_tests.rs"]
mod recipient_tests;
#[cfg(test)]
#[path = "runtime_tests.rs"]
mod runtime_tests;
#[cfg(test)]
#[path = "standing_tests.rs"]
mod standing_tests;
