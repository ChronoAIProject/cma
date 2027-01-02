//! Static ingress refusals and errors that keep their original storage custody.

use std::{error::Error, fmt};

use super::failure::AdmissionRefusal;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admitted_error_spec.rs");

/// Access the original payload through its counted owner.
pub trait AdmittedErrorOwner {
    type Error: 'static;
    type Policy;

    fn error(&self) -> &Self::Error;
    fn belongs_to(&self, policy: &Self::Policy) -> bool;
    fn requested_bytes(&self) -> usize;
}

/// Static failures carry no allocation. A dynamic failure keeps its storage
/// owner through classification, cloning and the final consumer's lifetime.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug)]
pub enum AdmittedError<E> {
    Refused(AdmissionRefusal),
    Unavailable(&'static str),
    Unsupported(&'static str),
    Adapter(E),
}

/// The exact output selected for formatting a failure.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AdmittedErrorDisplay<'a, E> {
    Refused(AdmissionRefusal),
    Message(&'static str, &'static str),
    Adapter(&'a E),
}

impl<E> AdmittedError<E> {
    // Rule — Return the original admission refusal only for the static refusal variant.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_refusal_rule(self, result)))]
    pub fn refusal(&self) -> Option<AdmissionRefusal> {
        match self {
            Self::Refused(refusal) => Some(*refusal),
            Self::Unavailable(_) | Self::Unsupported(_) | Self::Adapter(_) => None,
        }
    }

    // Projection — Borrow only the exact original dynamic owner.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_owner_rule(self, result)))]
    pub fn owner(&self) -> Option<&E> {
        match self {
            Self::Adapter(error) => Some(error),
            Self::Refused(_) | Self::Unavailable(_) | Self::Unsupported(_) => None,
        }
    }

    // Rule — Keep the exact refusal, static prefix and detail, or original dynamic owner.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures admitted_display_rule(self, result)))]
    pub fn display_case(&self) -> AdmittedErrorDisplay<'_, E> {
        match self {
            Self::Refused(refusal) => AdmittedErrorDisplay::Refused(*refusal),
            Self::Unavailable(detail) => {
                AdmittedErrorDisplay::Message("runtime unavailable: ", detail)
            }
            Self::Unsupported(detail) => {
                AdmittedErrorDisplay::Message("runtime capability is not supported: ", detail)
            }
            Self::Adapter(error) => AdmittedErrorDisplay::Adapter(error),
        }
    }
}

impl<E: AdmittedErrorOwner> AdmittedError<E> {
    // formal: core — Check the original dynamic owner against the original policy, or accept a static failure. | ingress_budget::admitted_error::AdmittedError::owner
    pub fn belongs_to(&self, policy: &E::Policy) -> bool {
        self.owner().is_none_or(|owner| owner.belongs_to(policy))
    }

    // formal: core — Borrow the original error payload only from the dynamic owner. | ingress_budget::admitted_error::AdmittedError::owner
    pub fn as_adapter(&self) -> Option<&E::Error> {
        self.owner().map(AdmittedErrorOwner::error)
    }

    // formal: core — Read the original dynamic owner's allowance, or zero for a static failure. | ingress_budget::admitted_error::AdmittedError::owner
    pub fn requested_bytes(&self) -> usize {
        self.owner().map_or(0, AdmittedErrorOwner::requested_bytes)
    }
}

impl<E> From<AdmissionRefusal> for AdmittedError<E> {
    // formal: no decision — Keep the supplied allocation-free refusal.
    fn from(refusal: AdmissionRefusal) -> Self {
        Self::Refused(refusal)
    }
}

impl<E: AdmittedErrorOwner> fmt::Display for AdmittedError<E>
where
    E::Error: Error,
{
    // formal: core — Format the exact display selection through the caller's formatter. | Formatter callback | Forward the original refusal, static text, or dynamic payload selected by the rule. | ingress_budget::admitted_error::AdmittedError::display_case
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.display_case() {
            AdmittedErrorDisplay::Refused(refusal) => fmt::Display::fmt(&refusal, formatter),
            AdmittedErrorDisplay::Message(prefix, detail) => write!(formatter, "{prefix}{detail}"),
            AdmittedErrorDisplay::Adapter(owner) => fmt::Display::fmt(owner.error(), formatter),
        }
    }
}

impl<E: AdmittedErrorOwner + fmt::Debug> Error for AdmittedError<E>
where
    E::Error: Error,
{
    // formal: core — Expose the same borrowed dynamic payload as the standard error source. | ingress_budget::admitted_error::AdmittedError::owner
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.as_adapter().map(|error| error as _)
    }
}
