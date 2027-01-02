use super::RetainedReviveBatch;
use layer2_core::sandbox::store::SandboxStoreError;
use sha2::{Digest, Sha256};

impl RetainedReviveBatch {
    pub(in crate::sandbox) fn fixture_replay_identity(
        &self,
    ) -> Result<(String, String), SandboxStoreError> {
        let encoded = serde_json::to_vec(self.dispatched.receipt())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        Ok((
            self.payload_sha256.clone(),
            format!("{:x}", Sha256::digest(encoded)),
        ))
    }
}

impl super::RetainedReviveRollback {
    pub(in crate::sandbox) fn fixture_paused_after_refusal(
        current: &layer2_core::sandbox::Sandbox,
        operation: super::OperationContext,
        at: &str,
    ) -> Result<layer2_core::sandbox::Sandbox, SandboxStoreError> {
        let source = current.retained_runtime_binding().unwrap().clone();
        let rollback = Self {
            suspended_generation: source.provision_generation.unwrap(),
            home_identity: current
                .retained_home_recovery()
                .unwrap()
                .home_identity
                .clone(),
            operation,
            source,
        };
        assert!(rollback.quiescence_proof(&rollback.operation).is_some());
        rollback.prepare_publication(current, at)
    }
}

#[test]
fn paused_revive_rollback_keeps_the_whole_postimage_and_first_error() {
    use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
    use crate::store::MongoSandboxStore;
    use layer2_core::sandbox::{
        SandboxRecoveryPause, SandboxRuntimeProvisionReservation, SandboxRuntimeUpdateRequest,
        SandboxRuntimeUpdateState, SandboxStatus, TypedFailure,
        lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    };

    let mut current = MongoSandboxStore::retained_pause_fixture_sandbox();
    let requested = current.updated_at.clone();
    let at = "2027-01-02T00:00:00Z";
    let at_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(&requested).unwrap()).unwrap() * 1_000;
    let pause = ActiveOpLease::successor(
        current.operation_lease(),
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        at_ms,
    )
    .unwrap();
    current
        .begin_pause(requested.clone(), None, pause.clone())
        .unwrap();
    current
        .complete_lifecycle_runtime_suspension(
            &pause.owner_member,
            pause.op_fence,
            requested.clone(),
        )
        .unwrap();
    let mut revive = ActiveOpLease::successor(
        current.operation_lease(),
        "revive".into(),
        MajorOpKind::ReviveSandbox,
        "member".into(),
        at_ms,
    )
    .unwrap();
    current
        .begin_revive(requested.clone(), revive.clone())
        .unwrap();
    revive.phase = OpExecPhase::FencingRollback;
    current.hydrate_operation_lease(Some(revive.clone()));

    let source = current.retained_runtime_binding().unwrap().clone();
    let predecessor = source.provision_generation.unwrap();
    let successor = predecessor + 1;
    current.lifecycle.runtime_generation_high_water = successor;
    current.lifecycle.runtime_provision = Some(SandboxRuntimeProvisionReservation {
        operation_id: revive.op_id.clone(),
        generation: successor,
    });
    let home = current
        .retained_home_recovery()
        .unwrap()
        .home_identity
        .clone();
    let operation = super::OperationContext {
        sandbox_id: current.id.clone(),
        resource: OperationResource::Sandbox,
        lease: revive,
        owner_epoch: 1,
        runtime_generation: successor,
        attempt: 1,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "retained-allocation".into(),
            claim: None,
            controller: None,
        },
    };
    let publish = |current: &_, stopped| {
        super::RetainedReviveRollback {
            operation: operation.clone(),
            source: source.clone(),
            home_identity: home.clone(),
            suspended_generation: stopped,
        }
        .prepare_publication(current, at)
    };
    current
        .hydrate_pending_followup_update(Some("image-next".into()))
        .unwrap();
    current.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: requested.clone(),
        observed_version: source.runtime_version.clone(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: "image-next".into(),
            requested_at: requested.clone(),
            automatic: true,
            started_at: None,
            completed_at: None,
            failed_at: None,
            failure: None,
            retained_transition: None,
        }),
    });

    for stopped in [predecessor, successor] {
        let mut expected = current.clone();
        if stopped == successor {
            let suspended = expected.lifecycle.suspended_runtime.as_mut().unwrap();
            suspended.provision_generation = Some(successor);
            suspended.boot_id = None;
            expected
                .lifecycle
                .home_recovery
                .as_mut()
                .unwrap()
                .source_generation = successor;
        }
        expected.lifecycle.runtime_provision = None;
        let request = expected
            .lifecycle
            .runtime_update
            .as_mut()
            .unwrap()
            .request
            .as_mut()
            .unwrap();
        request.started_at = Some(requested.clone());
        request.failed_at = Some(at.into());
        request.failure = Some(TypedFailure {
            class: "runtime_update_failed".into(),
            detail: "the runtime revive before image update did not complete".into(),
        });
        expected.hydrate_pending_followup_update(None).unwrap();
        expected
            .transition(SandboxStatus::Paused, at.into(), None)
            .unwrap();
        expected.validate().unwrap();
        assert_eq!(publish(&current, stopped).unwrap(), expected);
    }

    let mut different_pin = current.clone();
    different_pin
        .hydrate_pending_followup_update(Some("image-other".into()))
        .unwrap();
    let mut expected = different_pin.clone();
    expected.lifecycle.runtime_provision = None;
    expected.hydrate_pending_followup_update(None).unwrap();
    expected
        .transition(SandboxStatus::Paused, at.into(), None)
        .unwrap();
    expected.validate().unwrap();
    assert_eq!(publish(&different_pin, predecessor).unwrap(), expected);

    // A present resume-pause with no notice is still present. The model rejects
    // it in this fixture, where no interrupted pause owns that Home.
    let mut interrupted = current.clone();
    interrupted
        .lifecycle
        .home_recovery
        .as_mut()
        .unwrap()
        .resume_pause = Some(SandboxRecoveryPause { notice: None });
    let mut invalid = interrupted.clone();
    invalid.lifecycle.runtime_provision = None;
    invalid.hydrate_pending_followup_update(None).unwrap();
    invalid
        .transition(SandboxStatus::Paused, at.into(), None)
        .unwrap();
    let refusal = invalid.validate().unwrap_err().to_string();
    assert!(matches!(
        publish(&interrupted, predecessor),
        Err(SandboxStoreError::Corrupt(error)) if error == refusal
    ));

    let original = current.clone();
    assert!(matches!(
        publish(&current, successor + 1),
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(current, original);
    current.name.clear();
    let mut would_pause = current.clone();
    would_pause.lifecycle.runtime_provision = None;
    would_pause.hydrate_pending_followup_update(None).unwrap();
    would_pause
        .transition(SandboxStatus::Paused, at.into(), None)
        .unwrap();
    let validation = would_pause.validate().unwrap_err().to_string();
    assert!(
        matches!(publish(&current, predecessor), Err(SandboxStoreError::Corrupt(error)) if error == validation)
    );
    current.revision = u64::MAX;
    let transition = current
        .clone()
        .transition(SandboxStatus::Paused, at.into(), None)
        .unwrap_err()
        .to_string();
    assert_ne!(transition, validation);
    assert!(
        matches!(publish(&current, predecessor), Err(SandboxStoreError::Corrupt(error)) if error == transition)
    );
}
