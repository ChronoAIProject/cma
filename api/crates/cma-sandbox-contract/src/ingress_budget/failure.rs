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

/// Admission refusal needs no heap storage. Runtime errors retain their owner
/// through classification, cloning and the final caller's result lifetime.
#[derive(Clone, Debug)]
pub enum AdmittedError {
    Refused(AdmissionRefusal),
    Unavailable(&'static str),
    Unsupported(&'static str),
    Adapter(SharedOwned<AdapterError>),
}

impl AdmittedError {
    pub fn belongs_to(&self, policy: &super::IngressOwnershipPolicy) -> bool {
        match self {
            Self::Adapter(error) => error.belongs_to(policy),
            Self::Refused(_) | Self::Unavailable(_) | Self::Unsupported(_) => true,
        }
    }

    pub fn as_adapter(&self) -> Option<&AdapterError> {
        match self {
            Self::Adapter(error) => Some(error),
            Self::Refused(_) | Self::Unavailable(_) | Self::Unsupported(_) => None,
        }
    }

    pub fn refusal(&self) -> Option<AdmissionRefusal> {
        match self {
            Self::Refused(refusal) => Some(*refusal),
            Self::Adapter(_) | Self::Unavailable(_) | Self::Unsupported(_) => None,
        }
    }

    pub fn requested_bytes(&self) -> usize {
        match self {
            Self::Refused(_) | Self::Unavailable(_) | Self::Unsupported(_) => 0,
            Self::Adapter(error) => error.requested_bytes(),
        }
    }
}

impl From<AdmissionRefusal> for AdmittedError {
    fn from(refusal: AdmissionRefusal) -> Self {
        Self::Refused(refusal)
    }
}

impl From<SharedOwned<AdapterError>> for AdmittedError {
    fn from(error: SharedOwned<AdapterError>) -> Self {
        Self::Adapter(error)
    }
}

impl fmt::Display for AdmittedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => refusal.fmt(f),
            Self::Unavailable(detail) => write!(f, "runtime unavailable: {detail}"),
            Self::Unsupported(detail) => write!(f, "runtime capability is not supported: {detail}"),
            Self::Adapter(error) => fmt::Display::fmt(&**error, f),
        }
    }
}

impl std::error::Error for AdmittedError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.as_adapter().map(|error| error as _)
    }
}

#[cfg(test)]
#[path = "failure_tests.rs"]
mod tests;
