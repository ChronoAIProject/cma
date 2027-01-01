//! Compatibility exports for the canonical counted ingress types.

pub use cma_sandbox_contract::ingress_budget::*;

pub use crate::hosted::conversation_bounds;

#[path = "ingress_budget/source_erasure_caller.rs"]
pub(crate) mod source_erasure;
