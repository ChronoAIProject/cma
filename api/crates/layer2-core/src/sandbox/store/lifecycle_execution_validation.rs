use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_execution_support::valid_runtime_binding;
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
    let at = appended_at;
    let reconstruct = |advance: &dyn Fn(&mut Sandbox) -> Result<(), SandboxModelError>| {
        let mut expected = current.clone();
        advance(&mut expected).is_ok() && expected == *next
    };

    if current.status == SandboxStatus::Active && next.status == SandboxStatus::Pausing {
        return next.in_flight_operation().is_some_and(|lease| {
            reconstruct(&|expected| {
                expected.begin_pause(
                    at.into(),
                    next.lifecycle.paused_notice.clone(),
                    lease.clone(),
                )
            })
        });
    }

    let Some(lease) = current.in_flight_operation() else {
        return false;
    };
    if lease.phase != OpExecPhase::Executing
        || !matches!(
            lease.op_kind,
            MajorOpKind::PauseSandbox
                | MajorOpKind::ReviveSandbox
                | MajorOpKind::UpdateSandboxImage
        )
    {
        // Rollback publication uses its dedicated transaction with proof of
        // effect finality and the matching child and command settlement.
        return false;
    }
    let holder = &lease.owner_member;
    let fence = lease.op_fence;
    let recovery = matches!(
        lease.op_kind,
        MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
    );

    if let Some(receipt) = next
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .and_then(|state| state.quiescence.as_ref())
        .filter(|receipt| {
            current
                .lifecycle
                .unpublished_recovery
                .as_ref()
                .is_some_and(|state| state.quiescence.as_ref() != Some(*receipt))
        })
    {
        return lease.op_kind == MajorOpKind::UpdateSandboxImage
            && reconstruct(&|expected| {
                expected.complete_unpublished_runtime_quiescence(
                    receipt.clone(),
                    holder,
                    fence,
                    at.into(),
                )
            });
    }

    if next.status != current.status {
        return match (lease.op_kind, next.status) {
            (MajorOpKind::PauseSandbox, SandboxStatus::Paused) => reconstruct(&|expected| {
                expected.complete_lifecycle_runtime_suspension(holder, fence, at.into())
            }),
            (MajorOpKind::ReviveSandbox, SandboxStatus::Active) => {
                next.runtime.as_ref().is_some_and(|binding| {
                    reconstruct(&|expected| {
                        expected.publish_same_image_revival(lease, binding.clone(), at.into())
                    })
                })
            }
            (MajorOpKind::UpdateSandboxImage, SandboxStatus::Active) => {
                manual_update_published(current, next, at)
            }
            _ => false,
        };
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
    if next.runtime != current.runtime {
        if let Some(binding) = next.runtime.as_ref() {
            return recovery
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
        return false;
    }
    if current.lifecycle.runtime_provision.is_none() && next.lifecycle.runtime_provision.is_some() {
        return recovery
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
                    expected.park_failed_runtime_update(failure.clone(), lease, at.into())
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
    false
}

// formal: no decision — Borrow the existing binding including its exact bind time.
fn published_binding(
    binding: &crate::sandbox::RuntimeBinding,
) -> cma_operation_runner::fenced_timeout::image_update_rules::PublishedBinding<'_> {
    cma_operation_runner::fenced_timeout::image_update_rules::PublishedBinding {
        runtime: &binding.runtime_id,
        generation: binding.provision_generation,
        boot: binding.boot_id.as_deref(),
        image: &binding.runtime_version,
        bound_at: &binding.bound_at,
    }
}

// formal: blocked — Rebuild the proposed parent and accept only the exact image publication. | Sandbox aggregate validation | Use memory_image_binding, image_memory_parent with whole Sandbox equality and memory_image_publication on the actual rebuilt parent. | sandbox::store::memory::maintenance_tests::deleted::runtime_update_deleted_history_preserves_output_and_finishes_paused_on_same_home
fn manual_update_published(current: &Sandbox, next: &Sandbox, at: &str) -> bool {
    use cma_operation_runner::fenced_timeout::image_update_rules::{
        image_memory_parent, image_memory_source, memory_image_binding, memory_image_publication,
        MemoryImageEvidence, MemoryImageRead, MemoryImageStep,
    };
    let Some((target, home, binding)) = image_memory_source(
        current.admitted_runtime_update_target(),
        current.retained_home_recovery(),
        next.runtime.as_ref(),
    ) else {
        return false;
    };
    let original = current.retained_runtime_binding();
    let plan = memory_image_binding(
        MemoryImageEvidence {
            target,
            source_generation: home.source_generation,
            high_water: current.lifecycle.runtime_generation_high_water,
            original: original.map(|binding| binding.runtime_version.as_str()),
            rollback_image: current.lifecycle.rollback_image.as_deref(),
            at,
            resume_pause: home.resume_pause.is_some(),
            needs_credential: current.needs_service_access_credential(),
            quiescent: current.require_unpublished_runtime_quiescence().is_ok(),
            unpublished: current.lifecycle.unpublished_recovery.is_some(),
            valid_binding: valid_runtime_binding(binding, &binding.bound_at),
            retained_transition: current.admitted_retained_runtime_transition().is_some(),
            provisioning: current.lifecycle.runtime_provision.is_some(),
        },
        published_binding(binding),
        current.runtime.as_ref().map(published_binding),
    );
    let mut expected = current.clone();
    match memory_image_publication(&plan, MemoryImageRead::Pending) {
        MemoryImageStep::Bind(generation) => {
            let Some(original) = original else {
                return false;
            };
            expected.runtime = None;
            expected.lifecycle.suspended_runtime = Some(Box::new(original.clone()));
            let validated = expected.validate_resumed_binding(binding).is_ok();
            if !matches!(
                memory_image_publication(&plan, MemoryImageRead::Validated(validated)),
                MemoryImageStep::Complete
            ) {
                return false;
            }
            expected.lifecycle.suspended_runtime = None;
            expected.lifecycle.runtime_generation_high_water = generation;
            expected.runtime = Some(binding.clone());
        }
        MemoryImageStep::Complete => (),
        MemoryImageStep::Refuse | MemoryImageStep::Accept => return false,
    }
    let mut publish = || -> Result<(), SandboxModelError> {
        expected.complete_runtime_update_publication(at)?;
        expected.lifecycle.cancel_operation();
        expected.lifecycle.rollback_image = None;
        expected.work.settle(at.into());
        expected.transition(SandboxStatus::Active, at.into(), None)
    };
    let completed = publish().is_ok();
    let read = MemoryImageRead::Finished {
        completed,
        exact: image_memory_parent(completed, &expected, next, PartialEq::eq),
    };
    matches!(
        memory_image_publication(&plan, read),
        MemoryImageStep::Accept
    )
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
