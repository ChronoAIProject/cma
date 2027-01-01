//! Evidence from a freshly observed retired Runtime allocation.

use crate::provider_finality::RuntimeProviderIncarnation;

/// A fresh observation that the original allocation name and its owned Pods
/// are absent. Receipt-bound deletion has its own acknowledgement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeAllocationAbsence {
    original: RuntimeProviderIncarnation,
    runtime_version: String,
    pods_version: String,
}

impl RuntimeAllocationAbsence {
    // formal: no decision — Store the original incarnation and the exact two completed observations.
    pub fn new(
        original: RuntimeProviderIncarnation,
        runtime_version: String,
        pods_version: String,
    ) -> Self {
        Self {
            original,
            runtime_version,
            pods_version,
        }
    }

    // formal: no decision — Borrow the original observed runtime incarnation.
    pub fn original(&self) -> &RuntimeProviderIncarnation {
        &self.original
    }

    // formal: no decision — Borrow the original runtime and owned-Pod observation versions in order.
    pub fn observation_versions(&self) -> (&str, &str) {
        (&self.runtime_version, &self.pods_version)
    }
}
