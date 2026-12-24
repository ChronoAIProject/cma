//! Definitions that move to `cma-operation-runner`.

use super::*;

pub(super) fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}
