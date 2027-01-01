//! Bounded, content-free evidence of repeated runtime startup failure.

use cma_runtime_wire::runtime::RuntimeHandle;
use tokio::time::Instant;

use crate::error::RuntimeStartupFailureClass;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const START_LIMIT: u32 = 3;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[cfg_attr(verus_keep_ghost, verifier::external_body)]
pub struct RuntimeStartupFailure {
    pub class: RuntimeStartupFailureClass,
    pub consecutive: u32,
    probe: Option<RuntimeStartupProbe>,
}

impl std::fmt::Debug for RuntimeStartupFailure {
    // formal: no decision — Format the original three startup evidence fields.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RuntimeStartupFailure")
            .field("class", &self.class)
            .field("consecutive", &self.consecutive)
            .field("probe", &self.probe)
            .finish()
    }
}

impl Clone for RuntimeStartupFailure {
    // formal: no decision — Retain the same failure count, class and original probe.
    fn clone(&self) -> Self {
        Self {
            class: self.class,
            consecutive: self.consecutive,
            probe: self.probe.clone(),
        }
    }
}

impl PartialEq for RuntimeStartupFailure {
    // formal: core — Compare startup class and count before observing the complete optional probe. | Tokio monotonic instant and derived probe equality | Compare the original retained probes, including their deadlines, only after the class and count agree. | error::startup_equality::same_startup_evidence
    fn eq(&self, other: &Self) -> bool {
        crate::error::startup_equality::same_startup_evidence(
            self.class,
            other.class,
            self.consecutive,
            other.consecutive,
            || self.probe == other.probe,
        )
    }
}

impl Eq for RuntimeStartupFailure {}

/// Advisory scheduling evidence from the process that owns the startup breaker.
/// The deadline uses that process's monotonic clock and is never persisted.
#[derive(Clone, PartialEq, Eq)]
pub struct RuntimeStartupProbe {
    pub runtime: RuntimeHandle,
    pub sandbox_id: String,
    pub generation: u64,
    pub next_probe_at: Instant,
}

impl std::fmt::Debug for RuntimeStartupProbe {
    // formal: no decision — Format the existing probe or failure representation.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeStartupProbe")
            .finish_non_exhaustive()
    }
}

impl RuntimeStartupFailure {
    pub const START_LIMIT: u32 = START_LIMIT;

    // formal: no decision — Construct the same failure without a probe.
    pub fn new(class: RuntimeStartupFailureClass, consecutive: u32) -> Self {
        Self {
            class,
            consecutive,
            probe: None,
        }
    }

    // formal: no decision — Attach the same process-local probe.
    pub fn with_probe(mut self, probe: RuntimeStartupProbe) -> Self {
        self.probe = Some(probe);
        self
    }

    // formal: no decision — Borrow the existing optional probe.
    pub fn probe(&self) -> Option<&RuntimeStartupProbe> {
        self.probe.as_ref()
    }
}

impl std::fmt::Display for RuntimeStartupFailure {
    // formal: no decision — Format the existing probe or failure representation.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}; consecutive={}", self.class, self.consecutive)
    }
}
