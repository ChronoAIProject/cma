use cma_operation_runner::fenced_timeout::create_rollback_companion_rules::{
    create_failed_child, create_failed_write, create_failure_payload, CreateFailedChild, CreateFailedWrite,
};
use cma_operation_runner::fenced_timeout::{Confirmed, RollbackCause};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

pub fn check_create_failure_payload(cause: RollbackCause) {
    let payload = create_failure_payload(cause);
    let expired = create_failure_payload(RollbackCause::CreateCredentialExpiry);
    let refused = create_failure_payload(RollbackCause::EffectRefused);
    let deadline = create_failure_payload(RollbackCause::Deadline);
    assert((payload.0@ == "terminal_security"@ <==> cause is CreateCredentialExpiry) && expired.1@ == "The managed Sandbox credential expires within the safety margin"@ && refused.0@ == "sandbox_create_refused"@ && deadline.0@ == "sandbox_create_timeout"@ && deadline.1@ == refused.1@); // checks create_failure_payload_result with create_rollback_companion_client::check_create_failure_payload in fenced_timeout::create_rollback_companion::rollback_keeps_the_original_failure_class_and_detail
}

pub fn check_create_failed_write(observed: Confirmed<()>, kind: MajorOpKind) {
    let plan = create_failed_write(observed, kind);
    let provision = create_failed_write(Confirmed::Applied(()), MajorOpKind::ProvisionSandbox);
    let prepared = create_failed_write(Confirmed::Applied(()), MajorOpKind::ClaimPreparedSandbox);
    let old = create_failed_write(Confirmed::Replayed(()), kind);
    let stale = create_failed_write(Confirmed::StaleFence, kind);
    assert((plan is VerifyHome <==> observed is Applied) && (provision matches CreateFailedWrite::VerifyHome { fail_cold_workspace } && fail_cold_workspace) && (prepared matches CreateFailedWrite::VerifyHome { fail_cold_workspace } && !fail_cold_workspace) && old is ConfirmReplay && (stale matches CreateFailedWrite::Return(result) && result is StaleFence)); // checks create_failed_write_result with create_rollback_companion_client::check_create_failed_write in fenced_timeout::create_rollback_companion::rollback_children_are_written_only_by_the_applied_terminal
}

pub fn check_create_failed_child(startup: Option<u64>, workspace: Option<u32>) {
    let plan = create_failed_child(startup, workspace);
    let original = create_failed_child(Some(41u64), Some(23u32));
    let cold = create_failed_child(None::<u64>, Some(23u32));
    assert((plan is Startup <==> startup is Some) && (original matches CreateFailedChild::Startup(held) && held == 41) && (cold matches CreateFailedChild::WorkspaceEvent(event) && event == 23)); // checks create_failed_child_result with create_rollback_companion_client::check_create_failed_child in fenced_timeout::create_rollback_companion::rollback_children_are_written_only_by_the_applied_terminal
}

}
