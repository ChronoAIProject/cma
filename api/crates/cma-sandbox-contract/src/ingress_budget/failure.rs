//! Static refusals from shared ingress admission.

use std::{error::Error, fmt};

use super::SharedOwned;
use crate::AdapterError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("failure_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmissionRefusal {
    AtCapacity { phase: &'static str },
    InvalidPlan { phase: &'static str },
}

impl AdmissionRefusal {
    // Rule — Only capacity exhaustion takes the admitted capacity diagnostic.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ingress_refusal_capacity_rule(self, result)))]
    pub fn is_capacity(self) -> bool {
        matches!(self, Self::AtCapacity { .. })
    }

    // Rule — Keep the exact refusal message and the original allocation phase.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ingress_refusal_display_rule(self, result)))]
    pub fn display_parts(self) -> (&'static str, &'static str) {
        match self {
            Self::AtCapacity { phase } => ("ingress allocation capacity exhausted during ", phase),
            Self::InvalidPlan { phase } => (
                "ingress allocation plan exceeds its supported bounds during ",
                phase,
            ),
        }
    }
}

// Rule — Keep the acquired owner or return the original static refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_result_rule(reservation, refusal, result)))]
pub fn reservation_result<R>(reservation: Option<R>, refusal: AdmissionRefusal) -> Result<R, AdmissionRefusal> {
    match reservation {
        Some(owner) => Ok(owner),
        None => Err(refusal),
    }
}

// Rule — Retain the original reservation with the initialized value, or return the original static refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initialized_reservation_rule(initialized, reservation, result)))]
pub fn initialized_reservation<T, R>(
    initialized: Result<T, AdmissionRefusal>,
    reservation: R,
) -> Result<(T, R), AdmissionRefusal> {
    match initialized {
        Ok(value) => Ok((value, reservation)),
        Err(refusal) => Err(refusal),
    }
}

// Rule — Return the original source result only when the observation for its actual variant is admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures source_result_custody_rule(source, observed, result)))]
pub fn source_result_custody<T, E>(
    source: Result<T, E>,
    observed: Result<bool, bool>,
) -> Result<Result<T, E>, AdmissionRefusal> {
    match (&source, observed) {
        (Ok(_), Ok(true)) | (Err(_), Err(true)) => Ok(source),
        _ => Err(AdmissionRefusal::InvalidPlan { phase: "source result ownership" }),
    }
}

// Rule — Retain the original value only when its actual owner is admitted.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_owner_rule(value, admitted, refusal, result)))]
pub fn diagnostic_owner<T>(
    value: T,
    admitted: bool,
    refusal: AdmissionRefusal,
) -> Result<T, AdmissionRefusal> {
    if admitted { Ok(value) } else { Err(refusal) }
}

impl fmt::Display for AdmissionRefusal {
    // formal: core — Write the exact refusal text and original phase through the formatter. | ingress_budget::failure::AdmissionRefusal::display_parts
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (message, phase) = self.display_parts();
        write!(formatter, "{message}{phase}")
    }
}

impl Error for AdmissionRefusal {}

impl From<AdmissionRefusal> for AdapterError {
    // formal: core — Choose the original diagnostic from the exact allocation refusal. | ingress_budget::failure::AdmissionRefusal::is_capacity
    fn from(refusal: AdmissionRefusal) -> Self {
        if refusal.is_capacity() {
            super::diagnostic::make(
                Self::AtCapacity,
                format_args!("ingress allocation capacity exhausted"),
            )
        } else {
            super::sizing::invalid()
        }
    }
}

/// Runtime errors keep the original counted payload through their final consumer.
pub type AdmittedError = super::admitted_error::AdmittedError<SharedOwned<AdapterError>>;

impl super::admitted_error::AdmittedErrorOwner for SharedOwned<AdapterError> {
    type Error = AdapterError;
    type Policy = super::IngressOwnershipPolicy;

    // formal: no decision — Borrow the same counted error through its strong owner.
    fn error(&self) -> &AdapterError {
        self
    }

    // formal: no decision — Apply the original counted owner's policy comparison.
    fn belongs_to(&self, policy: &Self::Policy) -> bool {
        self.belongs_to(policy)
    }

    // formal: no decision — Read the original owner's reserved bytes.
    fn requested_bytes(&self) -> usize {
        self.requested_bytes()
    }
}

impl From<SharedOwned<AdapterError>> for AdmittedError {
    // formal: no decision — Preserve the exact supplied counted owner.
    fn from(error: SharedOwned<AdapterError>) -> Self {
        Self::Adapter(error)
    }
}

#[cfg(test)]
#[path = "failure_tests.rs"]
mod tests;
