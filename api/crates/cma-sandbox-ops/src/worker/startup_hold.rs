use super::{failure::WorkerFailure, failure_rules};
use layer3_adapter::RuntimeStartupFailureClass;
use std::time::Duration;

// formal: blocked — Project the provider's existing startup class into the closed proven detail code | failure_worker::startup_detail_rule
fn detail(class: RuntimeStartupFailureClass) -> &'static str {
    use failure_rules::StartupFailureKind;
    failure_rules::startup_detail(match class {
        RuntimeStartupFailureClass::ExitedBeforeServing => StartupFailureKind::ExitedBeforeServing,
        RuntimeStartupFailureClass::OutOfMemory => StartupFailureKind::OutOfMemory,
        RuntimeStartupFailureClass::Terminated => StartupFailureKind::Terminated,
    })
}

// formal: core — Project the exact configured Duration and durable attempt count into the fixed startup hold floor | worker::failure_rules::startup_hold_delay
pub fn delay(base: Duration, attempts: u32) -> Duration {
    let floor = failure_rules::startup_hold_delay(attempts);
    Duration::from_secs(floor).max(base)
}
impl WorkerFailure {
    // formal: blocked — Allocate the fixed proved startup failure diagnostic and preserve the retry hold flag | failure_worker::startup_detail_rule
    pub(super) fn startup_hold(class: RuntimeStartupFailureClass) -> Self {
        let mut failure = Self::retryable(detail(class));
        failure.startup_hold = true;
        failure
    }
}

#[cfg(test)]
mod tests {
    use super::super::adapter_failure::adapter_failure;
    use super::*;
    use layer2_core::sandbox::work_retry::WorkRetryFailure;
    use layer3_adapter::{AdapterError, RuntimeStartupFailure};

    #[test]
    fn startup_hold_mapping_is_retryable_and_has_only_fixed_diagnostics() {
        for class in [
            RuntimeStartupFailureClass::ExitedBeforeServing,
            RuntimeStartupFailureClass::OutOfMemory,
            RuntimeStartupFailureClass::Terminated,
        ] {
            let failure = adapter_failure(AdapterError::RuntimeStartupHold(
                RuntimeStartupFailure::new(class, u32::MAX),
            ));
            assert!(failure.is_retryable());
            assert_eq!(failure.retry_kind(), WorkRetryFailure::Transient);
            assert!(failure.is_startup_hold());
            let unavailable = adapter_failure(AdapterError::Unavailable("temporary".into()));
            assert!(!unavailable.is_startup_hold());
            assert_eq!(failure.typed().class, "retryable_transient");
            assert_eq!(failure.typed().class, unavailable.typed().class);
            assert_eq!(failure.detail(), detail(class));
        }
    }

    #[test]
    fn durable_startup_hold_attempts_keep_the_floor_and_cap() {
        assert_eq!(
            (0..7)
                .map(|n| delay(Duration::from_secs(1), n).as_secs())
                .collect::<Vec<_>>(),
            [30, 60, 120, 240, 300, 300, 300]
        );
        assert_eq!(
            delay(Duration::from_secs(600), u32::MAX),
            Duration::from_secs(600)
        );
    }
}
