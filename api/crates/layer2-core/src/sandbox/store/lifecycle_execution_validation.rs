use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{Sandbox, SandboxCheckpointRef, SandboxModelError, SandboxStatus};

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

    let Some(lease) = current.in_flight_operation() else {
        return false;
    };
    let holder = &lease.owner_member;
    let fence = lease.op_fence;
    let at = appended_at;
    let reconstruct = |advance: &dyn Fn(&mut Sandbox) -> Result<(), SandboxModelError>| {
        let mut expected = current.clone();
        advance(&mut expected).is_ok() && expected == *next
    };

    if lease.op_kind == MajorOpKind::PauseSandbox && lease.phase == OpExecPhase::FencingRollback {
        return next.status == SandboxStatus::Active
            && reconstruct(&|expected| {
                expected.complete_pause_cancellation(
                    next.work.ready_at.clone(),
                    holder,
                    fence,
                    at.into(),
                )
            });
    }
    if lease.phase != OpExecPhase::Executing
        || !matches!(
            lease.op_kind,
            MajorOpKind::PauseSandbox
                | MajorOpKind::ReviveSandbox
                | MajorOpKind::UpdateSandboxImage
        )
    {
        return false;
    }

    if current.credential.current != next.credential.current {
        return next.credential.current.as_ref().is_some_and(|authority| {
            reconstruct(&|expected| {
                expected.replace_lifecycle_service_access_credential(
                    authority.clone(),
                    holder,
                    fence,
                    at.into(),
                )
            })
        });
    }
    if next.status == SandboxStatus::Failed {
        return next.failure.as_ref().is_some_and(|failure| {
            reconstruct(&|expected| {
                expected
                    .fail_lifecycle(failure.detail.clone(), holder, fence, at.into())
                    .map(|_| ())
            })
        });
    }
    if next.runtime != current.runtime {
        if let Some(binding) = next.runtime.as_ref() {
            return recovery_lease.is_some()
                && reconstruct(&|expected| {
                    if expected.admitted_retained_runtime_transition().is_some() {
                        let evidence =
                            next.lifecycle
                                .retained_startup_policy
                                .as_ref()
                                .ok_or_else(|| {
                                    SandboxModelError::invalid_value(
                                        "sandbox.lifecycle.retained_startup_policy",
                                    )
                                })?;
                        expected.bind_retained_lifecycle_runtime(
                            binding.clone(),
                            evidence.observation.clone(),
                            holder,
                            fence,
                            at.into(),
                        )
                    } else {
                        expected.bind_lifecycle_runtime(binding.clone(), holder, fence, at.into())
                    }
                });
        }
        return matches!(
            lease.op_kind,
            MajorOpKind::PauseSandbox | MajorOpKind::UpdateSandboxImage
        ) && reconstruct(&|expected| {
            if next.lifecycle.suspended_runtime.is_some() {
                expected.complete_lifecycle_runtime_suspension(holder, fence, at.into())
            } else {
                expected.complete_lifecycle_runtime_teardown(holder, fence, at.into())
            }
        });
    }
    if current.lifecycle.runtime_provision.is_none() && next.lifecycle.runtime_provision.is_some() {
        return recovery_lease.is_some()
            && reconstruct(&|expected| {
                expected
                    .reserve_lifecycle_runtime_generation(
                        next.lifecycle.runtime_generation_high_water,
                        holder,
                        fence,
                        at.into(),
                    )
                    .map(|_| ())
            });
    }
    if let Some(failure) = next
        .runtime_update_request()
        .and_then(|request| request.failure.as_ref())
    {
        if current
            .runtime_update_request()
            .and_then(|request| request.failure.as_ref())
            != Some(failure)
        {
            return lease.op_kind == MajorOpKind::UpdateSandboxImage
                && reconstruct(&|expected| {
                    expected.park_failed_runtime_update(failure.clone(), holder, fence, at.into())
                });
        }
    }
    if current.status == next.status
        && next.work.attempts == current.work.attempts.saturating_add(1)
    {
        return reconstruct(&|expected| {
            expected.retry_lifecycle(next.work.ready_at.clone(), holder, fence, at.into())
        });
    }
    if next.status != current.status {
        return match (lease.op_kind, next.status) {
            (MajorOpKind::PauseSandbox, SandboxStatus::Paused) => {
                reconstruct(&|expected| expected.publish_lifecycle_paused(holder, fence, at.into()))
            }
            (
                MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage,
                SandboxStatus::Active | SandboxStatus::Pausing,
            ) => reconstruct(&|expected| {
                expected.publish_lifecycle_active(
                    next.work.ready_at.clone(),
                    holder,
                    fence,
                    at.into(),
                )
            }),
            _ => false,
        };
    }

    // Compare model-owned, custody-qualified transitions in full. The Agent and
    // event validators independently require exact child scope and evidence.
    match lease.op_kind {
        MajorOpKind::PauseSandbox | MajorOpKind::UpdateSandboxImage
            if reconstruct(&|expected| {
                expected.complete_lifecycle_persistent_pause(holder, fence, at.into())
            }) || reconstruct(&|expected| {
                expected.complete_lifecycle_agent_pause(holder, fence, at.into())
            }) =>
        {
            true
        }
        _ if recovery_lease.is_some() => [
            Sandbox::complete_lifecycle_credential_delivery,
            Sandbox::complete_lifecycle_home_restore,
            Sandbox::complete_lifecycle_conversation_reopen,
            Sandbox::publish_lifecycle_queue_progress,
            Sandbox::complete_lifecycle_queued_message_delivery,
        ]
        .iter()
        .any(|advance| reconstruct(&|expected| advance(expected, holder, fence, at.into()))),
        _ => false,
    }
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
