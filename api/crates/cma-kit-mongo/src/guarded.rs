//! Outcomes of the session-bound writes for lifecycle documents.

#[path = "guarded_types.rs"]
mod types;
pub use types::{FenceCheck, PreemptionOutcome, TransitionOutcome};
