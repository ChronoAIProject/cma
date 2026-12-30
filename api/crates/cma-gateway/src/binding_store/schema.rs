//! Startup observations needed by retained binding reads and writes.
use super::require_unique_index;
pub use crate::rules::binding_fence_rules::BindingSafety;
use layer2_core::sandbox::store::SandboxStoreError;

impl BindingSafety {
    // Proof open — Prove forwarding of the retained key-index observation.
    pub fn require_keys(self) -> Result<(), SandboxStoreError> {
        require_unique_index(self.keys_verified())
    }

    // Proof open — Prove forwarding of the retained association-index observation.
    pub fn require_associations(self) -> Result<(), SandboxStoreError> {
        require_unique_index(self.associations_verified())
    }

    // Proof open — Prove forwarding of the retained preparation-index observation.
    pub fn require_preparations(self) -> Result<(), SandboxStoreError> {
        require_unique_index(self.preparations_verified())
    }
}
