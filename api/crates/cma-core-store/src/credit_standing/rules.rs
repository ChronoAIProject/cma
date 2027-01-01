//! Decide whether admission needs a standing read on the caller's session.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum AdmissionRead<S, P> {
    Allowed,
    Unavailable,
    Check(S, P),
}

/// Rule — Without a standing service the admission is allowed. An installed
/// service requires the original preflight before it can read the payer.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures admission_read_rule(standing, preflight, read)))]
pub fn admission_read<S, P>(standing: Option<S>, preflight: Option<P>) -> AdmissionRead<S, P> {
    match (standing, preflight) {
        (None, _) => AdmissionRead::Allowed,
        (Some(_), None) => AdmissionRead::Unavailable,
        (Some(service), Some(check)) => AdmissionRead::Check(service, check),
    }
}
