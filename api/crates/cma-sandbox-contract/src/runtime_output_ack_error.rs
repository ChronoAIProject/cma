//! Allocation-free failures from the counted runtime acknowledgement queue.

use std::{error::Error, fmt};

use crate::ingress_budget::failure::AdmissionRefusal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_output_ack_error_spec.rs");

/// No variant contains a heap allocation or implies durable consumption.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdmittedAckError {
    IdentityTooLarge,
    Poisoned,
    Full,
    Closed,
    InvalidCapacity,
    OwnershipRequired,
    Admission(AdmissionRefusal),
}

/// Fixed outcomes used by the legacy adapter translation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckErrorDisposition {
    Rejected(&'static str),
    Unavailable(&'static str),
    AtCapacity(&'static str),
    Unsupported(&'static str),
    Admission(AdmissionRefusal),
}

impl AdmittedAckError {
    // Rule — Preserve each original acknowledgement category and diagnostic or carry the exact admission refusal.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ack_error_disposition_rule(self, result)))]
    pub fn disposition(self) -> AckErrorDisposition {
        use AckErrorDisposition as D;

        match self {
            Self::IdentityTooLarge => {
                D::Rejected("runtime acknowledgement identity exceeds its bound")
            }
            Self::Poisoned => D::Unavailable("runtime acknowledgement queue is poisoned"),
            Self::Full => D::AtCapacity("runtime acknowledgement queue is full"),
            Self::Closed => D::Unavailable("runtime acknowledgement link ended"),
            Self::InvalidCapacity => D::Rejected("acknowledgement capacity must be positive"),
            Self::OwnershipRequired => {
                D::Unsupported("runtime acknowledgement has no admitted queue")
            }
            Self::Admission(refusal) => D::Admission(refusal),
        }
    }
}

impl From<AdmissionRefusal> for AdmittedAckError {
    // formal: no decision — Carry the original static admission refusal unchanged.
    fn from(refusal: AdmissionRefusal) -> Self {
        Self::Admission(refusal)
    }
}

impl fmt::Display for AdmittedAckError {
    // formal: core — Write the original fixed text or display the unchanged admission refusal. | runtime_output_ack_error::AdmittedAckError::disposition
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        use AckErrorDisposition as D;

        match self.disposition() {
            D::Rejected(detail)
            | D::Unavailable(detail)
            | D::AtCapacity(detail)
            | D::Unsupported(detail) => formatter.write_str(detail),
            D::Admission(refusal) => fmt::Display::fmt(&refusal, formatter),
        }
    }
}

impl Error for AdmittedAckError {}
