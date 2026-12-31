//! Bounded, content-free evidence of repeated runtime startup failure.

use cma_runtime_wire::runtime::RuntimeHandle;
use tokio::time::Instant;

use crate::error::RuntimeStartupFailureClass;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeStartupFailure {
    pub class: RuntimeStartupFailureClass,
    pub consecutive: u32,
    probe: Option<RuntimeStartupProbe>,
}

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
    // formal: no decision — Emit the fixed redacted type marker without reading probe fields.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeStartupProbe")
            .finish_non_exhaustive()
    }
}

impl RuntimeStartupFailure {
    pub const START_LIMIT: u32 = 3;

    // formal: no decision — Carry the exact class and count into evidence with an empty probe.
    pub fn new(class: RuntimeStartupFailureClass, consecutive: u32) -> Self {
        Self {
            class,
            consecutive,
            probe: None,
        }
    }

    // formal: no decision — Replace the optional probe with the exact supplied observation.
    pub fn with_probe(mut self, probe: RuntimeStartupProbe) -> Self {
        self.probe = Some(probe);
        self
    }

    // formal: no decision — Borrow the optional recorded probe.
    pub fn probe(&self) -> Option<&RuntimeStartupProbe> {
        self.probe.as_ref()
    }
}

impl std::fmt::Display for RuntimeStartupFailure {
    // formal: core — Format the proved startup class label and original consecutive count. | Formatting boundary | Emit the exact class label and count without reading the optional probe. | error::RuntimeStartupFailureClass::as_str
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}; consecutive={}",
            self.class.as_str(),
            self.consecutive
        )
    }
}

/// Opaque identities supplied by the runtime provider, with no format interpretation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartupIncarnation {
    pub boot: String,
    pub process: String,
    pub restart: u32,
}

#[derive(Clone, Debug)]
pub struct StartupTermination {
    pub process: String,
    pub failed: bool,
    pub class: RuntimeStartupFailureClass,
    pub finished_at: std::time::SystemTime,
}

/// Previous termination from the currently proved runtime container's history.
#[derive(Clone, Debug)]
pub struct StartupHistory {
    pub class: RuntimeStartupFailureClass,
    pub duration: std::time::Duration,
}
