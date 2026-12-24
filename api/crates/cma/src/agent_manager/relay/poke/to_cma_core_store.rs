//! Definitions that move to `cma-core-store`.

use super::*;

impl WorkKind {
    // Generic `/poke` hints must not wake `PreparedBuffer`: prepared consumptions
    // arrive on `/internal/relay/v1/prepared` and local cutovers notify their lane directly.
    pub(super) const ALL: [Self; 5] = [
        Self::Sandbox,
        Self::Workspace,
        Self::Agent,
        Self::Outbox,
        Self::WarmPool,
    ];
}
