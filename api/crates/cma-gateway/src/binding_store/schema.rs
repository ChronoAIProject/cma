//! Startup observations needed by retained binding reads and writes.
use super::require_unique_index;
use layer2_core::sandbox::store::SandboxStoreError;

#[derive(Clone, Copy, Debug, Default)]
pub struct BindingSafety {
    keys: bool,
    associations: bool,
    preparations: bool,
}

impl BindingSafety {
    // Proof open — Prove the exact index name and that observing one index preserves all prior observations.
    pub fn observe(&mut self, name: Option<&str>) {
        match name {
            Some("record.key_sha256_1") => self.keys = true,
            Some("binding_generation_agent") => self.associations = true,
            Some("binding_id_1_generation_1") => self.preparations = true,
            _ => {}
        }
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
