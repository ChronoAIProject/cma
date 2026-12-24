//! Definitions that move to `cma-core-store`.

use super::*;

pub(super) fn create_corrupt(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

pub(super) fn create_guarded_error(error: GuardedWriteError) -> ApplyError {
    match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(message) => create_corrupt(message),
    }
}
