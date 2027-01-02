//! Decide whether a Restart is admitted or answered again, and what follows a refused admission.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the key of a request finds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Requested<R> {
    /// This acceptance already answers the request.
    Repeated(R),
    New,
}

/// A refused admission, with what its driver error says.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Refused<D, E> {
    Domain(D),
    Driver {
        error: E,
        transient: bool,
        /// Another admission wrote the same key first.
        taken: bool,
    },
}

/// What follows a refused admission.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RefusedStep<D, E> {
    Again,
    Refuse(D),
    Fail(E),
}

// Rule — A stored acceptance answers its request, and only a request without one is admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_request_rule(stored, result)))]
pub fn requested<R>(stored: Option<R>) -> Requested<R> {
    match stored {
        Some(record) => Requested::Repeated(record),
        None => Requested::New,
    }
}

// Rule — A refusal is reported unchanged. A transient driver error and a key that is taken are run again, and every other driver error is a failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures restart_refusal_rule(refused, result)))]
pub fn refused_step<D, E>(refused: Refused<D, E>) -> RefusedStep<D, E> {
    match refused {
        Refused::Domain(error) => RefusedStep::Refuse(error),
        Refused::Driver {
            error,
            transient,
            taken,
        } => {
            if transient || taken {
                RefusedStep::Again
            } else {
                RefusedStep::Fail(error)
            }
        }
    }
}
