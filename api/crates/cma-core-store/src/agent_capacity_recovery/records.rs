//! Check the exact result that a recovery carrier binds.

use layer2_core::sandbox::store::SandboxStoreError;

mod result;
pub mod shape;
pub use result::{publication_values, result_phase, ResultBinding};

// formal: blocked — Construct the fixed corrupt carrier error. | Rust String conversion | The fixed text is copied into the shared error. | recovery_carrier_shape::stored_carrier_keeps_every_field_type_and_refuses_each_other_form
pub fn invalid() -> SandboxStoreError {
    SandboxStoreError::Corrupt("capacity recovery work is invalid".into())
}
