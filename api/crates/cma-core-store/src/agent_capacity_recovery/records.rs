//! Check the exact result that a recovery carrier binds.

use layer2_core::sandbox::store::SandboxStoreError;

mod result;
pub mod shape;
pub use result::{publication_values, result_phase, ResultBinding};

// formal: no decision — Construct the fixed corrupt carrier error.
pub fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("capacity recovery work is invalid".into())
}
