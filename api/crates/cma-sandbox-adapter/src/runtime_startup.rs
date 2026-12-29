//! Bounded, content-free evidence of repeated runtime startup failure.

use tokio::time::Instant;

pub use cma_sandbox_contract::error::RuntimeStartupFailureClass;

pub type RuntimeStartupFailure = cma_sandbox_contract::error::RuntimeStartupFailure<Instant>;

/// Advisory scheduling evidence from the process that owns the startup breaker.
/// The deadline uses that process's monotonic clock and is never persisted.
pub type RuntimeStartupProbe = cma_sandbox_contract::error::RuntimeStartupProbe<Instant>;

/// Opaque identities supplied by the runtime provider, with no format interpretation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StartupIncarnation {
    pub boot: String,
    pub process: String,
    pub restart: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct StartupTermination {
    pub process: String,
    pub failed: bool,
    pub class: RuntimeStartupFailureClass,
    pub finished_at: std::time::SystemTime,
}

/// Previous termination from the currently proved runtime container's history.
#[derive(Clone, Debug)]
pub(crate) struct StartupHistory {
    pub class: RuntimeStartupFailureClass,
    pub duration: std::time::Duration,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AdapterError;

    #[test]
    fn startup_hold_is_content_free_and_preserves_loss_semantics_and_context() {
        for (class, label) in [
            (
                RuntimeStartupFailureClass::ExitedBeforeServing,
                "exited_before_serving",
            ),
            (RuntimeStartupFailureClass::OutOfMemory, "out_of_memory"),
            (RuntimeStartupFailureClass::Terminated, "terminated"),
        ] {
            let failure = RuntimeStartupFailure::new(class, 3);
            assert_eq!(class.as_str(), label);
            let error = AdapterError::RuntimeStartupHold(failure);
            assert!(error.is_runtime_loss());
            assert_eq!(error.clone().context("unretained runtime text"), error);
            assert_eq!(
                error.to_string(),
                format!("runtime startup hold: {label}; consecutive=3")
            );
        }
    }
}
