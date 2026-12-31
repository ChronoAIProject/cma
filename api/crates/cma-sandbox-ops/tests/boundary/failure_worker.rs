use cma_sandbox_ops::worker::adapter_failure::adapter_failure;
use cma_sandbox_ops::worker::failure::{funding_failure, WorkerFailure};
use cma_sandbox_ops::worker::failure_rules::*;
use cma_sandbox_ops::worker::startup_hold::delay;
use layer2_core::sandbox::work_retry::WorkRetryFailure;
use layer3_adapter::agent_sandbox::NativeClaimGuardReason;
use layer3_adapter::{AdapterError, RuntimeStartupFailure, RuntimeStartupFailureClass};
use std::time::Duration;

#[test]
fn failure_class_rule() {
    assert!(WorkerFailure::retryable("fixture").is_retryable());
    assert_eq!(
        WorkerFailure::retryable("fixture").retry_kind(),
        WorkRetryFailure::Transient
    );
    assert!(!WorkerFailure::terminal_security("fixture").is_retryable());
    assert_eq!(
        WorkerFailure::terminal_security("fixture").retry_kind(),
        WorkRetryFailure::ExternalAction
    );
    assert_eq!(
        WorkerFailure::waiting("fixture").retry_kind(),
        WorkRetryFailure::Waiting
    );
}

#[test]
fn stale_fence_rule() {
    assert!(WorkerFailure::new("stale_fence", "fixture", false).is_stale_fence());
    assert!(!WorkerFailure::retryable("fixture").is_stale_fence());
}

#[test]
fn use_generic_detail_rule() {
    assert_eq!(
        WorkerFailure::retryable("\n\u{0001} ").detail(),
        "lifecycle operation failed"
    );
    assert_eq!(WorkerFailure::retryable("a\u{0085}b").detail(), "ab");
    assert_eq!(
        WorkerFailure::retryable("\u{00a0}\u{3000}").detail(),
        "lifecycle operation failed"
    );
    assert_eq!(
        WorkerFailure::retryable(" \u{200b} ").detail(),
        " \u{200b} "
    );
    assert_eq!(
        WorkerFailure::retryable(" \u{202f}x ").detail(),
        " \u{202f}x "
    );
    assert_eq!(
        WorkerFailure::retryable(&"é".repeat(257)).detail(),
        &"é".repeat(256)
    );
}

#[test]
fn adapter_claim_rule() {
    let pending = adapter_failure(AdapterError::NativeClaimNotReady(
        NativeClaimGuardReason::Pending,
    ));
    assert!(pending.is_retryable());
    assert!(pending.native_claim_pending());
    assert_eq!(
        pending.detail(),
        "native claim is not ready; original identity retained"
    );
    let unscheduled = adapter_failure(AdapterError::NativeClaimNotReady(
        NativeClaimGuardReason::Unschedulable,
    ));
    assert!(unscheduled.is_retryable());
    assert!(!unscheduled.native_claim_pending());
    assert_eq!(
        unscheduled.detail(),
        "runtime pod could not be scheduled; original identity retained"
    );
}

#[test]
fn startup_detail_rule() {
    let failure = adapter_failure(AdapterError::RuntimeStartupHold(
        RuntimeStartupFailure::new(RuntimeStartupFailureClass::OutOfMemory, 9),
    ));
    assert!(failure.is_startup_hold());
    assert_eq!(
        failure.detail(),
        "runtime startup is held after repeated startup failures (out_of_memory)"
    );
    assert!(!adapter_failure(AdapterError::Unavailable("fixture".into())).is_startup_hold());
    assert_eq!(
        startup_detail(StartupFailureKind::Terminated),
        "runtime startup is held after repeated startup failures (terminated)"
    );
}

#[test]
fn startup_hold_delay_rule() {
    assert_eq!(delay(Duration::from_secs(1), 0), Duration::from_secs(30));
    assert_eq!(delay(Duration::from_secs(1), 3), Duration::from_secs(240));
    assert_eq!(
        delay(Duration::from_secs(1), u32::MAX),
        Duration::from_secs(300)
    );
    assert_eq!(delay(Duration::from_secs(600), 5), Duration::from_secs(600));
}

#[test]
fn funding_failure_rule() {
    use cma_sandbox_ops::funding::FundingError;
    let retry = funding_failure(FundingError::Conflict);
    assert!(retry.is_retryable());
    assert_eq!(retry.detail(), "prepaid funding recovery is pending");
    let refused = funding_failure(FundingError::NotEnrolled);
    assert!(!refused.is_retryable());
    assert_eq!(refused.typed().class, "resource_quota");
    let invalid = funding_failure(FundingError::Invalid("fixture".into()));
    assert_eq!(invalid.typed().class, "terminal_security");
}

#[test]
fn install_failure_rule() {
    use cma_sandbox_ops::worker::install_failure::install_failure;
    let failure = install_failure(AdapterError::Rejected(
        "private command [7] private command 8".into(),
    ));
    assert_eq!(failure.detail(), "sandbox install command 7 failed");
    let first_invalid = install_failure(AdapterError::Rejected("command nope command 9".into()));
    assert_eq!(first_invalid.detail(), "sandbox install command failed");
    let incomplete = install_failure(AdapterError::Rejected("private command".into()));
    assert_eq!(incomplete.detail(), "sandbox install command failed");
    let overflow = install_failure(AdapterError::Rejected("command 4294967296".into()));
    assert_eq!(overflow.detail(), "sandbox install command failed");
}
