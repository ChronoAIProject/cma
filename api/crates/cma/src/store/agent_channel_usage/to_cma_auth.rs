//! Definitions that move to `cma-auth`.

use super::*;

#[derive(Debug)]
pub(in super::super) enum UsageError {
    Driver(mongodb::error::Error),
    Domain(SandboxStoreError),
}

impl From<mongodb::error::Error> for UsageError {
    fn from(value: mongodb::error::Error) -> Self {
        Self::Driver(value)
    }
}

impl From<SandboxStoreError> for UsageError {
    fn from(value: SandboxStoreError) -> Self {
        Self::Domain(value)
    }
}

impl From<ReadError> for UsageError {
    fn from(value: ReadError) -> Self {
        use layer2_core::resource_access::ResourceAccessStoreError;
        match value {
            ReadError::Driver(error) => Self::Driver(error),
            ReadError::Domain(ResourceAccessStoreError::NotFound) => {
                Self::Domain(SandboxStoreError::NotFound)
            }
            ReadError::Domain(ResourceAccessStoreError::Conflict) => {
                Self::Domain(SandboxStoreError::Conflict)
            }
            ReadError::Domain(_) => Self::Domain(SandboxStoreError::Corrupt(
                "channel usage lineage is invalid".into(),
            )),
        }
    }
}
