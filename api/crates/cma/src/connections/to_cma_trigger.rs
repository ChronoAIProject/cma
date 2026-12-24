//! Definitions that move to `cma-trigger`.

use super::*;

#[derive(Debug)]
pub(super) enum Error {
    Domain(SubscriptionError),
    Source(AdmittedError),
}

impl From<SubscriptionError> for Error {
    fn from(error: SubscriptionError) -> Self {
        Self::Domain(error)
    }
}

impl From<AdmittedError> for Error {
    fn from(error: AdmittedError) -> Self {
        Self::Source(error)
    }
}

impl From<AdmissionRefusal> for Error {
    fn from(error: AdmissionRefusal) -> Self {
        Self::Source(error.into())
    }
}

impl From<CacheDecodeError> for Error {
    fn from(error: CacheDecodeError) -> Self {
        match error {
            CacheDecodeError::Account(error) => Self::Domain(error),
            CacheDecodeError::Refused(error) => error.into(),
        }
    }
}
