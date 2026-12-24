//! Definitions that move to `cma-sandbox-ops`.

use super::*;

pub(super) fn invalid(field: &'static str) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::InvalidTransaction(field))
}
