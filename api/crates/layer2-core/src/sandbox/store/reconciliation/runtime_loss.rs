use super::*;
use crate::sandbox::SandboxInterruption;

/// Keep the exact triggering observation with its admitted recovery operation.
pub(super) fn recover_sandbox(
    current: &Sandbox,
    recovered_agents: &[Agent],
    request: &SandboxRuntimeLossRequest,
) -> Result<Sandbox, SandboxStoreError> {
    let mut sandbox = current.clone();
    let observed = SandboxInterruption {
        cause: request.interruption_cause,
        detected_at: request.observed_at.clone(),
        memory_limit_mib: current.profile.content.memory_mib,
    };
    if current.status != SandboxStatus::Retiring {
        // The aggregate validates interrupted Pause recovery while establishing
        // its new numbered Revive. Supply the actual observation first.
        sandbox.lifecycle.interruption = Some(observed.clone());
    }
    sandbox
        .recover_runtime_loss(
            recovered_agents,
            request.retain_runtime,
            request.observed_at.clone(),
        )
        .map_err(|error| corrupt(&error.to_string()))?;
    if current.status != SandboxStatus::Retiring {
        let same_recovery = current
            .in_flight_operation()
            .zip(sandbox.in_flight_operation())
            .is_some_and(|(before, after)| {
                matches!(
                    before.op_kind,
                    MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
                ) && before.op_id == after.op_id
                    && before.op_kind == after.op_kind
                    && before.originating_fence() == after.originating_fence()
            });
        sandbox.lifecycle.interruption = Some(if same_recovery {
            current.lifecycle.interruption.clone().unwrap_or(observed)
        } else {
            observed
        });
        sandbox
            .validate()
            .map_err(|error| corrupt(&error.to_string()))?;
    }
    Ok(sandbox)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle::ActiveOpLease;
    use crate::sandbox::lifecycle_test_support::{retained_launch_home, sandbox, IDLE_AT, NOW};
    use crate::sandbox::SandboxInterruptionCause;

    #[test]
    fn interrupted_pause_and_repeated_revive_keep_exact_observation() {
        let mut parent = sandbox();
        parent.lifecycle.home = Some(Box::new(retained_launch_home(&parent.id)));
        parent.lifecycle.runtime_generation_high_water = 1;
        let runtime = parent.runtime.as_mut().unwrap();
        runtime.provision_generation = Some(1);
        let binding = runtime.clone();
        let at_ms = i64::try_from(seconds_from_rfc3339(IDLE_AT).unwrap()).unwrap() * 1_000;
        let pause = ActiveOpLease::successor(
            None,
            "fixture-pause".into(),
            MajorOpKind::PauseSandbox,
            "worker".into(),
            at_ms,
        )
        .unwrap();
        parent
            .begin_pause(IDLE_AT.into(), Some("fixture pause".into()), pause.clone())
            .unwrap();
        let mut request = SandboxRuntimeLossRequest {
            sandbox_id: parent.id.clone(),
            expected_revision: parent.revision,
            expected_runtime: parent.runtime.clone(),
            retain_runtime: false,
            native_retirement_finality: false,
            interruption_cause: SandboxInterruptionCause::OutOfMemory,
            observed_at: NOW.into(),
        };
        let mut recovered = recover_sandbox(&parent, &[], &request).unwrap();
        let original = recovered.lifecycle.interruption.clone().unwrap();
        let revive = recovered.in_flight_operation().unwrap().clone();
        assert_eq!(original.cause, SandboxInterruptionCause::OutOfMemory);
        assert_eq!(original.detected_at, NOW);
        assert_eq!(revive.op_kind, MajorOpKind::ReviveSandbox);
        assert_ne!(revive.op_id, pause.op_id);
        assert!(recovered
            .retained_home_recovery()
            .unwrap()
            .resume_pause
            .is_some());

        recovered.runtime = Some(binding);
        request.expected_revision = recovered.revision;
        request.expected_runtime = recovered.runtime.clone();
        request.interruption_cause = SandboxInterruptionCause::RuntimeRestarted;
        request.observed_at = "2026-09-05T00:31:00Z".into();
        let again = recover_sandbox(&recovered, &[], &request).unwrap();
        assert_eq!(again.lifecycle.interruption, Some(original));
        let successor = again.in_flight_operation().unwrap();
        assert_eq!(successor.op_id, revive.op_id);
        assert_eq!(successor.originating_fence(), revive.originating_fence());
        assert_eq!(successor.deadline_at_ms, revive.deadline_at_ms);
        assert!(successor.op_fence > revive.op_fence);
    }
}
