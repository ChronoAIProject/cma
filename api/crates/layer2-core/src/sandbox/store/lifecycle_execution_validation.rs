use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{Sandbox, SandboxCheckpointRef};

pub(super) fn checkpoint_sandbox_advanced(
    current: &Sandbox,
    next: &Sandbox,
    checkpoint: &SandboxCheckpointRef,
    appended_at: &str,
) -> bool {
    let Some(lease) = current
        .lifecycle
        .background_checkpoint
        .as_ref()
        .and_then(|capture| capture.work.lease.as_ref())
    else {
        return false;
    };
    let mut expected = current.clone();
    expected
        .publish_background_checkpoint(
            checkpoint.clone(),
            &lease.holder,
            lease.fence,
            appended_at.into(),
        )
        .is_ok()
        && expected == *next
}

pub(super) fn lifecycle_sandbox_advanced(
    current: &Sandbox,
    next: &Sandbox,
    appended_at: &str,
) -> bool {
    let recovery_lease = current.in_flight_operation().filter(|lease| {
        lease.phase == OpExecPhase::Executing
            && matches!(
                lease.op_kind,
                MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
            )
    });
    let current_recovery = current.lifecycle.unpublished_recovery.as_ref();
    let recorded_quiescence = next
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .and_then(|recovery| recovery.quiescence.as_ref())
        .filter(|receipt| {
            current_recovery.is_some_and(|recovery| recovery.quiescence.as_ref() != Some(*receipt))
        });
    if let Some(receipt) = recorded_quiescence {
        let Some(lease) =
            recovery_lease.filter(|lease| lease.op_kind == MajorOpKind::UpdateSandboxImage)
        else {
            return false;
        };
        let mut expected = current.clone();
        return expected
            .complete_unpublished_runtime_quiescence(
                receipt.clone(),
                &lease.owner_member,
                lease.op_fence,
                appended_at.into(),
            )
            .is_ok()
            && expected == *next;
    }

    if let (Some(lease), Some(source)) = (recovery_lease, current.retained_home_recovery()) {
        let mut expected = current.clone();
        if expected
            .complete_lifecycle_home_verification(
                source,
                &lease.owner_member,
                lease.op_fence,
                appended_at.into(),
            )
            .is_ok()
            && expected == *next
        {
            return true;
        }
    }

    false
}

pub(super) fn custom_authority_preserved(current: &Sandbox, next: &Sandbox) -> bool {
    match (
        &current.lifecycle.custom_runtime,
        &next.lifecycle.custom_runtime,
    ) {
        (None, None) => true,
        (Some(current), Some(next)) => {
            current.migration == next.migration
                && current.source_generation == next.source_generation
                && current.admission_basis == next.admission_basis
        }
        _ => false,
    }
}
