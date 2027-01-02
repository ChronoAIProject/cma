use cma_operation_runner::fenced_timeout::create_rollback_companion_rules::{
    create_failed_child, create_failed_write, create_failure_payload, CreateFailedChild,
    CreateFailedWrite,
};
use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
use cma_sandbox_domain::lease::MajorOpKind::{ClaimPreparedSandbox, ProvisionSandbox};

#[test]
fn rollback_keeps_the_original_failure_class_and_detail() {
    assert_eq!(
        create_failure_payload(RollbackCause::Deadline),
        (
            "sandbox_create_timeout",
            "Sandbox creation did not complete"
        )
    );
    assert_eq!(
        create_failure_payload(RollbackCause::EffectRefused),
        (
            "sandbox_create_refused",
            "Sandbox creation did not complete"
        )
    );
    assert_eq!(
        create_failure_payload(RollbackCause::CreateCredentialExpiry),
        (
            "terminal_security",
            "The managed Sandbox credential expires within the safety margin"
        )
    );
}

#[test]
fn rollback_children_are_written_only_by_the_applied_terminal() {
    assert_eq!(
        create_failed_write(Confirmed::Applied(()), ProvisionSandbox),
        CreateFailedWrite::VerifyHome {
            fail_cold_workspace: true
        }
    );
    assert_eq!(
        create_failed_write(Confirmed::Applied(()), ClaimPreparedSandbox),
        CreateFailedWrite::VerifyHome {
            fail_cold_workspace: false
        }
    );
    assert_eq!(
        create_failed_write(Confirmed::Replayed(()), ClaimPreparedSandbox),
        CreateFailedWrite::ConfirmReplay
    );
    assert_eq!(
        create_failed_write(Confirmed::Superseded, ProvisionSandbox),
        CreateFailedWrite::Return(Confirmed::Superseded)
    );
    assert_eq!(
        create_failed_child(Some(41u64), Some(23u32)),
        CreateFailedChild::Startup(41)
    );
    assert_eq!(
        create_failed_child(None::<u64>, Some(23u32)),
        CreateFailedChild::WorkspaceEvent(23)
    );
    assert_eq!(
        create_failed_child::<u64, u32>(None, None),
        CreateFailedChild::None
    );
}
