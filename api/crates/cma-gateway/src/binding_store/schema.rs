//! Startup observations needed by retained binding reads and writes.
use super::index_check_result;
pub use crate::rules::binding_fence_rules::BindingSafety;
use crate::rules::binding_fence_rules::{
    check_association_index, check_key_index, check_preparation_index,
};
use layer2_core::sandbox::store::SandboxStoreError;

impl BindingSafety {
    // formal: core — Convert the checked key index refusal to Layer 2 SandboxStoreError. | rules::binding_fence_rules::check_key_index
    pub fn require_keys(self) -> Result<(), SandboxStoreError> {
        index_check_result(check_key_index(self))
    }

    // formal: core — Convert the checked association index refusal to Layer 2 SandboxStoreError. | rules::binding_fence_rules::check_association_index
    pub fn require_associations(self) -> Result<(), SandboxStoreError> {
        index_check_result(check_association_index(self))
    }

    // formal: core — Convert the checked preparation index refusal to Layer 2 SandboxStoreError. | rules::binding_fence_rules::check_preparation_index
    pub fn require_preparations(self) -> Result<(), SandboxStoreError> {
        index_check_result(check_preparation_index(self))
    }
}
