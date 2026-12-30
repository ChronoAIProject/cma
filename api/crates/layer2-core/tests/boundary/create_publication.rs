use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::{lease::OpExecPhase, status::SandboxStatus};
use layer2_core::sandbox::store::create_publication_rules::{
    create_failure_description, create_success_revision,
};

#[test]
fn only_the_exact_executing_create_advances_the_parent() {
    use OpExecPhase::{Executing, FencingRollback};
    use SandboxStatus::{Active, Provisioning};

    assert_eq!(
        create_success_revision("a", "a", Provisioning, Executing, 1, 7),
        Some(8)
    );
    assert_eq!(
        create_success_revision("a", "b", Provisioning, Executing, 1, 7),
        None
    );
    assert_eq!(
        create_success_revision("a", "a", Active, Executing, 1, 7),
        None
    );
    assert_eq!(
        create_success_revision("a", "a", Provisioning, FencingRollback, 1, 7),
        None
    );
    assert_eq!(
        create_success_revision("a", "a", Provisioning, Executing, 2, 7),
        None
    );
    assert_eq!(
        create_success_revision("a", "a", Provisioning, Executing, 1, u64::MAX),
        None
    );
}

#[test]
fn rollback_keeps_each_exact_create_diagnostic() {
    assert_eq!(
        create_failure_description(RollbackCause::Deadline),
        (
            "sandbox_create_timeout",
            "Sandbox creation did not complete"
        )
    );
    assert_eq!(
        create_failure_description(RollbackCause::EffectRefused),
        (
            "sandbox_create_refused",
            "Sandbox creation did not complete"
        )
    );
    assert_eq!(
        create_failure_description(RollbackCause::CreateCredentialExpiry),
        (
            "terminal_security",
            "The managed Sandbox credential expires within the safety margin"
        )
    );
}
