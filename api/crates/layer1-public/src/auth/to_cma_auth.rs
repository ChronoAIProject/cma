//! Definitions that move to `cma-auth`.

use super::*;

/// A credential delegated for exactly one outbound request.
#[derive(Clone)]
pub struct DelegatedCredential(pub(super) String);

impl DelegatedCredential {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn value(&self) -> &str {
        &self.0
    }

    pub fn into_value(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl std::fmt::Debug for DelegatedCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "DelegatedCredential(<redacted {} bytes>)", self.0.len())
    }
}

impl Drop for DelegatedCredential {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
