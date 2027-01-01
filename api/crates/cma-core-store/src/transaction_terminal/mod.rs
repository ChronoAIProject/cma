//! MongoDB transaction session isolation and custody accounting.

pub mod command_timing;
pub mod guarded;
pub mod isolated_pool;
#[doc(hidden)]
pub mod isolated_pool_rules;
pub mod publication;
#[doc(hidden)]
pub mod publication_rules;
pub mod quarantine;
pub mod quarantine_metrics;
#[doc(hidden)]
pub mod terminal_rules;

pub use guarded::{
    box_future, join_cleanup, kill_session, run_admitted, run_admitted_until_settled,
    session_has_mismatched_member_permit, session_is_admitted_for, with_member_permit,
    with_member_permit_until_settled, AdmittedTransaction, GuardedSession, GuardedTerminal,
    SessionPermit, TerminalSession,
};
pub use quarantine::{QuarantineCapacity, QuarantineScope, QuarantinedSession};
