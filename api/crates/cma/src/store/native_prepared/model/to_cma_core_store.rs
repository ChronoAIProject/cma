//! Definitions that move to `cma-core-store`.

use super::*;

pub(in super::super) fn digest<T: Serialize>(value: &T) -> Result<String, SandboxStoreError> {
    content_digest(value).map_err(|e| corrupt(&e.to_string()))
}

pub(in super::super) fn corrupt(message: &str) -> SandboxStoreError {
    SandboxStoreError::Corrupt(format!("native prepared: {message}"))
}
