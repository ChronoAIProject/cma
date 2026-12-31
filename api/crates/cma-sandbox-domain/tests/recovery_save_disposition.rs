use cma_sandbox_domain::recovery_save_disposition::{
    recovery_attempt_preserved, recovery_save_disposition, RecoverySaveDisposition,
};
use cma_sandbox_domain::status::SandboxStatus;

#[test]
fn only_retiring_or_retired_without_recovery_can_drop_custody() {
    use RecoverySaveDisposition::{Preserve, Retiring};
    for status in [SandboxStatus::Retiring, SandboxStatus::Retired] {
        assert_eq!(recovery_save_disposition(status, false), Retiring);
        assert_eq!(recovery_save_disposition(status, true), Preserve);
    }
    for status in [
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Failed,
    ] {
        assert_eq!(recovery_save_disposition(status, false), Preserve);
        assert_eq!(recovery_save_disposition(status, true), Preserve);
    }
}

#[test]
fn ordinary_saves_require_the_exact_attempt_bit() {
    assert!(recovery_attempt_preserved(false, false));
    assert!(recovery_attempt_preserved(true, true));
    assert!(!recovery_attempt_preserved(false, true));
    assert!(!recovery_attempt_preserved(true, false));
}
