//! Preserve exact control refusals and delegate unavailable message formatting.

use super::rules::{control_failure, ControlFailure, Publication, StorageFailure};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_store_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PublicationStoreError<C, S> {
    Missing,
    Corrupt(C),
    Other(S),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PublicationControlError<C, S, D> {
    TurnUnsettled,
    Conflict,
    Missing,
    Corrupt(C),
    Unavailable(S),
    Driver(D),
}

// Rule — Keep missing and corrupt storage errors exact, and format all other storage failures as unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    publication_control_error_result(error, result),
))]
pub fn publication_control_error<C, S, D>(
    error: Publication<StorageFailure<PublicationStoreError<C, S>, D>>,
) -> PublicationControlError<C, S, D> {
    match control_failure(error) {
        ControlFailure::TurnUnsettled => PublicationControlError::TurnUnsettled,
        ControlFailure::Conflict => PublicationControlError::Conflict,
        ControlFailure::Domain(PublicationStoreError::Missing) => PublicationControlError::Missing,
        ControlFailure::Domain(PublicationStoreError::Corrupt(detail)) => {
            PublicationControlError::Corrupt(detail)
        }
        ControlFailure::Domain(PublicationStoreError::Other(error)) => {
            PublicationControlError::Unavailable(error)
        }
        ControlFailure::Driver(error) => PublicationControlError::Driver(error),
    }
}
