//! All owners contend on one transaction fence before consuming global capacity.
use super::*;

mod launches;

mod to_cma_core_store;
pub(super) use to_cma_core_store::admit;

impl MongoSandboxStore {
    /// Zero leaves operator policy as the only retained-home ceiling. Enable a
    /// deployment hard cap only after every writer implements the shared fence.
    pub(crate) fn with_global_sandbox_limit(mut self, limit: u16) -> Self {
        self.global_sandbox_limit = limit;
        self
    }
}
