//! Startup observations needed by retained binding reads and writes.
use super::require_unique_index;
use crate::rules::binding_fence_rules::binding_index_observation;
use layer2_core::sandbox::store::SandboxStoreError;

#[derive(Clone, Copy, Debug, Default)]
pub struct BindingSafety {
    keys: bool,
    associations: bool,
    preparations: bool,
}

impl BindingSafety {
    // Proof open — Prove exact field correspondence around the verified observation rule.
    pub fn observe(&mut self, name: Option<&str>) {
        (self.keys, self.associations, self.preparations) =
            binding_index_observation((self.keys, self.associations, self.preparations), name);
    }

    // formal: no decision — Return the retained key-index observation.
    pub fn keys_verified(self) -> bool {
        self.keys
    }

    // formal: no decision — Return the retained association-index observation.
    pub fn associations_verified(self) -> bool {
        self.associations
    }

    // Proof open — Prove forwarding of the retained key-index observation.
    pub fn require_keys(self) -> Result<(), SandboxStoreError> {
        require_unique_index(self.keys)
    }

    // Proof open — Prove forwarding of the retained association-index observation.
    pub fn require_associations(self) -> Result<(), SandboxStoreError> {
        require_unique_index(self.associations)
    }

    // Proof open — Prove forwarding of the retained preparation-index observation.
    pub fn require_preparations(self) -> Result<(), SandboxStoreError> {
        require_unique_index(self.preparations)
    }
}
