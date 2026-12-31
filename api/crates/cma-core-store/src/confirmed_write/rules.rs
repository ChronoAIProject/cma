//! Pure decision of a write attempt that ended before its commit was sent.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Why an attempt sent no commit. `transient` is the driver's own label.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum UnsentWrite<R, E> {
    /// The transaction did not start. Its starter has cleaned up.
    NotStarted {
        transient: bool,
        error: E,
    },
    Driver {
        transient: bool,
        error: E,
    },
    Refused(R),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum UnsentEnd<R, E> {
    Again(E),
    Unavailable(E),
    Refused(R),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct UnsentStep<R, E> {
    pub abort: bool,
    pub end: UnsentEnd<R, E>,
}

/// Rule — Every started transaction without a commit is aborted. Only a failure that the driver calls transient is repeated. Every other failure and every refusal keeps its own error.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures unsent_write_step_rule(unsent, step)))]
pub fn unsent_write_step<R, E>(unsent: UnsentWrite<R, E>) -> UnsentStep<R, E> {
    let (abort, transient, error) = match unsent {
        UnsentWrite::Refused(refusal) => {
            return UnsentStep {
                abort: true,
                end: UnsentEnd::Refused(refusal),
            }
        }
        UnsentWrite::NotStarted { transient, error } => (false, transient, error),
        UnsentWrite::Driver { transient, error } => (true, transient, error),
    };
    let end = if transient {
        UnsentEnd::Again(error)
    } else {
        UnsentEnd::Unavailable(error)
    };
    UnsentStep { abort, end }
}
