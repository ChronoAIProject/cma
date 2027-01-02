//! Outcomes of the session-bound writes for lifecycle documents.

#[path = "guarded_types.rs"]
mod types;
pub use types::{FenceCheck, PreemptionOutcome, TransitionOutcome};

mod unknown_commit;
pub mod unknown_commit_rules;
pub use unknown_commit::{
    read_after_unknown_commit, start_unknown_commit_causal_session, start_unknown_commit_snapshot,
    start_unknown_commit_transaction,
};
