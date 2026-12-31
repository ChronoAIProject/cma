//! Keep transactional helper failures typed until their owning retry loop.
use super::ApplyError;
use layer2_core::sandbox::SandboxStoreError;
use mongodb::error::Error;

pub enum HelperError {
    Domain(SandboxStoreError),
    Driver(Error),
}

impl HelperError {
    // formal: no decision — Keep the original domain error or pass the unchanged driver error to the supplied converter.
    pub fn into_store_error(self, driver: fn(Error) -> SandboxStoreError) -> SandboxStoreError {
        match self {
            Self::Domain(error) => error,
            Self::Driver(error) => driver(error),
        }
    }
}

impl From<SandboxStoreError> for HelperError {
    // formal: no decision — Retain the original typed domain error.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}

impl From<HelperError> for ApplyError {
    // formal: no decision — Preserve the original error category and payload when lifting it into ApplyError.
    fn from(error: HelperError) -> Self {
        match error {
            HelperError::Domain(error) => Self::Domain(error),
            HelperError::Driver(error) => Self::Driver(error),
        }
    }
}
