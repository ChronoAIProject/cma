use std::time::Duration;

use cma_pools::prepared_retirement::{
    cleanup_read_repeats, home_cleanup, retirement_gate, HomeCleanup, RetirementGate, RetiringHome,
};
use layer2_core::sandbox::{WarmSandbox, WarmSandboxState};
use layer3_adapter::{AdapterError, RuntimeHandle, SandboxAdapter};

use super::rejected;

const CLEANUP_GC_BUDGET: Duration = Duration::from_secs(10);
const CLEANUP_GC_INITIAL_POLL: Duration = Duration::from_millis(100);
const CLEANUP_GC_MAX_POLL: Duration = Duration::from_millis(250);

pub(in crate::sandbox) async fn release_idle_transport(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
) {
    let Some(runtime) = record.runtime.as_ref() else {
        return;
    };
    if let Some(retirement) = adapter.runtime_retirement() {
        retirement
            .release_idle_transport(&RuntimeHandle::new(&runtime.runtime_id))
            .await;
    }
}

// formal: blocked — Store each step of the cleanup before the Home is released. | layer3_adapter::SandboxAdapter and futures | cma_pools::prepared_retirement::retirement_gate and home_cleanup decide. The Home is released only after the cleanup has no step left. | sandbox::worker_tests::native_prepared_tests::native_prepared_retire_step_polls_transient_gc_without_30s_stall
/// Native Claim/member cleanup is persisted before releasing its exact home.
pub(crate) async fn retire_step(
    adapter: &dyn SandboxAdapter,
    record: &WarmSandbox,
) -> layer3_adapter::Result<WarmSandbox> {
    record.validate().map_err(|e| rejected(&e.to_string()))?;
    match retirement_gate(record.state) {
        RetirementGate::Ended => return Ok(record.clone()),
        RetirementGate::NotRetiring => {
            return Err(rejected(
                "native prepared cleanup requires durable retirement",
            ))
        }
        RetirementGate::Start => {}
    }
    super::release_idle_transport(adapter, record).await;
    let mut next = record.clone();
    let home = record.home.as_deref();
    let observed = home.map(|home| {
        let native = home.native_pool.as_deref();
        RetiringHome {
            owned: native.is_some(),
            planned: native.is_some_and(|native| native.cleanup.is_some()),
            cleaned: native.is_some_and(|native| native.cleaned),
        }
    });
    let reads_again = match home_cleanup(observed) {
        HomeCleanup::OwnerUnknown => {
            return Err(rejected(
                "prepared cleanup requires exact native home authority",
            ))
        }
        HomeCleanup::CleanUp { reads_again } => reads_again,
        HomeCleanup::Nothing => false,
    };
    if let Some(home) = home {
        let cleanup = if reads_again {
            poll_gc_absent(|| super::super::home_native::next_cleanup(adapter, home)).await?
        } else {
            super::super::home_native::next_cleanup(adapter, home).await?
        };
        if let Some(home) = cleanup {
            next.home = Some(Box::new(home));
            return Ok(next);
        }
        let home = next.home.as_mut().expect("retained exact home");
        poll_gc_absent(|| {
            let mut candidate = home.clone();
            async move {
                super::super::home::release_home(adapter, &mut candidate).await?;
                Ok(candidate)
            }
        })
        .await
        .map(|released| *home = released)?;
    }
    next.state = WarmSandboxState::Retired;
    Ok(next)
}

// formal: blocked — Wait between reads that returned Unavailable and return every other adapter error immediately. | layer3_adapter::AdapterError, tokio::time and futures | cma_pools::prepared_retirement::cleanup_read_repeats uses the exact error variant and the observed deadline. | sandbox::native_prepared::retirement::tests::slow_pending_gc_read_retries_until_absence_or_deadline, sandbox::native_prepared::retirement::tests::other_gc_errors_return_unchanged_without_waiting
async fn poll_gc_absent<T, F, Fut>(mut op: F) -> layer3_adapter::Result<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = layer3_adapter::Result<T>>,
{
    let deadline = tokio::time::Instant::now() + CLEANUP_GC_BUDGET;
    let mut interval = CLEANUP_GC_INITIAL_POLL;
    loop {
        let started = tokio::time::Instant::now();
        match op().await {
            Ok(value) => return Ok(value),
            Err(error) => {
                let unavailable = matches!(error, AdapterError::Unavailable(_));
                if unavailable {
                    tokio::time::sleep_until((started + interval).min(deadline)).await;
                }
                let expired = tokio::time::Instant::now() >= deadline;
                if !cleanup_read_repeats(unavailable, expired) {
                    return Err(error);
                }
                interval = (interval * 2).min(CLEANUP_GC_MAX_POLL);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::{sleep, Instant};

    #[tokio::test(start_paused = true)]
    async fn other_gc_errors_return_unchanged_without_waiting() {
        use layer3_adapter::{
            agent_sandbox::{
                NativeClaimGuardReason, RuntimeCapacityFailure, RuntimeCapacityReason,
                RuntimePermitKind, RuntimeWorkloadClass,
            },
            wire::v4::InitializeWorkspaceFailureEvidence,
            AgentSkillUpgradeRefusal, RuntimeContractMismatch, RuntimeStartupFailure,
            RuntimeStartupFailureClass, RuntimeTargetStartupExit,
        };

        for error in [
            AdapterError::PromptNotWritten("transport closed before write".into()),
            AdapterError::InputAuthorityUnavailable("authority read unavailable".into()),
            AdapterError::DesktopStarting,
            AdapterError::DesktopFailed,
            AdapterError::NativeClaimNotReady(NativeClaimGuardReason::Pending),
            AdapterError::Rejected("request refused".into()),
            AdapterError::InitializeWorkspaceDiscarded(InitializeWorkspaceFailureEvidence {
                rt_op_id: "workspace-init".into(),
                workspace_id: "wks_fixture".into(),
                name: "project".into(),
                authority_fence: 9,
                reason: "staging discarded".into(),
            }),
            AdapterError::AdmittedSandboxSpecDrift,
            AdapterError::NativePoolConfigurationDrift,
            AdapterError::NativePoolBindingUidMismatch,
            AdapterError::NativePoolTargetWatermarkDrift,
            AdapterError::NativePoolTargetSuperseded,
            AdapterError::NativePoolDrainUnrecordedClaim,
            AdapterError::NativePoolDrainAttachedMember,
            AdapterError::NativePoolDefinitionAbsent {
                pool: true,
                template: false,
            },
            AdapterError::AccessRevoked,
            AdapterError::StaleFence { current_fence: 9 },
            AdapterError::SkillUpgradeRefused(AgentSkillUpgradeRefusal::Modified),
            AdapterError::OperationIdentityConflict("different operation".into()),
            AdapterError::RuntimeLedgerHold("open mutation receipt".into()),
            AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
                RuntimeStartupFailureClass::ExitedBeforeServing,
                3,
            )),
            AdapterError::AtCapacity("target class".into()),
            AdapterError::TransactionCleanupCapacityExhausted,
            AdapterError::RuntimeCapacity(RuntimeCapacityFailure {
                kind: RuntimePermitKind::Request,
                class: RuntimeWorkloadClass::Ordinary,
                reason: RuntimeCapacityReason::Exhausted,
            }),
            AdapterError::Unsupported("named capability".into()),
            AdapterError::RuntimeContractMismatch(RuntimeContractMismatch {
                image: "fixture".into(),
                expected: "4".into(),
                found: None,
            }),
            AdapterError::RuntimeTargetStartupExited(RuntimeTargetStartupExit {
                sandbox_uid: "fixture-sandbox".into(),
                pod_uid: "fixture-pod".into(),
                generation: 1,
                target_image: "fixture".into(),
                container_id: "fixture-container".into(),
                exit_code: 1,
                reason: None,
            }),
        ] {
            let started = Instant::now();
            let mut reads = 0;
            let result = poll_gc_absent::<(), _, _>(|| {
                reads += 1;
                std::future::ready(Err(error.clone()))
            })
            .await;
            assert_eq!(reads, 1, "{error:?}");
            assert_eq!(started.elapsed(), Duration::ZERO, "{error:?}");
            assert_eq!(result, Err(error));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn slow_pending_gc_read_retries_until_absence_or_deadline() {
        let budget = Duration::from_secs(10);
        for disappears in [true, false] {
            let started = Instant::now();
            let mut reads = 0;
            let result = poll_gc_absent(|| {
                assert!(
                    started.elapsed() < budget,
                    "read started after GC budget expired"
                );
                reads += 1;
                let first = reads == 1;
                async move {
                    if first {
                        sleep(Duration::from_millis(150)).await;
                    } else if disappears {
                        return Ok(());
                    }
                    Err(AdapterError::Unavailable("claim deletion pending".into()))
                }
            })
            .await;

            if disappears {
                assert_eq!(result, Ok(()));
                assert_eq!(reads, 2);
            } else {
                assert!(matches!(result, Err(AdapterError::Unavailable(_))));
                let elapsed = started.elapsed();
                assert!(elapsed >= budget && elapsed <= budget + Duration::from_millis(1));
            }
        }
    }
}
