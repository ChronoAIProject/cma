//! Settlement of shared Sandbox debt evidence.

pub use cma_sandbox_domain::outbox_debt::SettlementGate;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outbox_shared_values_spec.rs");

// Rule — Retirement closes only when neither missing evidence nor unresolved debt remains.
#[cfg_attr(verus_keep_ghost, verus_spec(closed => ensures outbox_settlement_closed_rule(gate, closed)))]
pub fn outbox_settlement_closed(gate: &SettlementGate) -> bool {
    gate.missing.is_empty() && gate.unresolved.is_empty()
}
