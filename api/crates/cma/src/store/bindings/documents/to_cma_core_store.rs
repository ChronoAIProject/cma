//! Definitions that move to `cma-core-store`.

use super::*;

pub(in super::super) fn integer(value: u64) -> Result<i64, SandboxStoreError> {
    signed(value, "binding version").map_err(SandboxStoreError::Corrupt)
}
