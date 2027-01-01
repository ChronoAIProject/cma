use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Sandbox, SandboxStatus};

use crate::sandbox::worker::fenced_timeout::{
    OperationContext, OperationResource, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    QuiescenceTarget,
};
use crate::sandbox::worker::lifecycle::native_pause_revive::cancelled_pause_snapshot;
use crate::store::MongoSandboxStore;

#[test]
fn cancel_pause_reuses_live_runtime_and_releases_exact_hold_after_restart() {
    let active = MongoSandboxStore::retained_pause_fixture_sandbox();
    let runtime = active.runtime.as_ref().unwrap();
    let boot = runtime.boot_id.as_deref().unwrap();
    let generation = runtime.provision_generation.unwrap();
    let at = "2026-01-02T03:04:05Z";
    let admitted_at_ms =
        i64::try_from(layer2_core::seconds_from_rfc3339(at).unwrap()).unwrap() * 1000;
    let mut lease = ActiveOpLease::successor(
        active.operation_lease(),
        "fixture-pause".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        admitted_at_ms,
    )
    .unwrap();
    let mut pausing = active.clone();
    pausing.begin_pause(at.into(), None, lease.clone()).unwrap();
    let home = pausing
        .retained_home_recovery()
        .unwrap()
        .home_identity
        .clone();
    lease.phase = OpExecPhase::FencingRollback;
    pausing.hydrate_operation_lease(Some(lease.clone()));
    let rollback = OperationContext {
        sandbox_id: active.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation: generation,
        attempt: 0,
        quiescence_target: QuiescenceTarget::RetainedRuntime {
            runtime_id: runtime.runtime_id.clone(),
            boot_id: boot.into(),
            home_identity: home.clone(),
        },
    };
    let observation =
        |boot_id: &str, action_key: &str, closed| QuiescenceEvidence::RetainedRuntime {
            authority: QuiescenceAuthority {
                action_key: action_key.into(),
                runtime_generation: generation,
                owner_member: rollback.lease.owner_member.clone(),
                owner_epoch: rollback.owner_epoch,
            },
            runtime_id: runtime.runtime_id.clone(),
            boot_id: boot_id.into(),
            home_identity: home.clone(),
            suspend_dispatch_closed: closed,
            original_runtime_ready: true,
        };

    let release = rollback.quiescence_key().to_string();
    assert!(QuiescenceProof::confirm(&rollback, observation(boot, &release, false)).is_none());
    assert!(QuiescenceProof::confirm(&rollback, observation(boot, "other-pause", true)).is_none());
    let replacement_boot = "b".repeat(32);
    assert!(
        QuiescenceProof::confirm(&rollback, observation(&replacement_boot, &release, true))
            .is_none()
    );
    let proof = QuiescenceProof::confirm(&rollback, observation(boot, &release, true)).unwrap();

    let mut restarted: Sandbox =
        serde_json::from_value(serde_json::to_value(&pausing).unwrap()).unwrap();
    restarted.hydrate_operation_lease(Some(rollback.lease.clone()));
    assert!(proof.matches(&rollback));
    let resumed = cancelled_pause_snapshot(&restarted, &rollback, at).unwrap();
    assert_eq!(resumed.status, SandboxStatus::Active);
    assert_eq!(resumed.runtime, active.runtime);
    assert_eq!(resumed.lifecycle.home, active.lifecycle.home);
    assert!(resumed.in_flight_operation().is_none());
    assert_eq!(resumed.operation_lease(), Some(&rollback.lease));
    assert!(resumed.lifecycle.suspended_runtime.is_none());

    let mut changed_home = restarted.clone();
    changed_home
        .lifecycle
        .home_recovery
        .as_mut()
        .unwrap()
        .home_identity = "other-home".into();
    assert_eq!(
        cancelled_pause_snapshot(&changed_home, &rollback, at),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        cancelled_pause_snapshot(&restarted, &rollback, "missing-time"),
        Err(SandboxStoreError::Conflict)
    );

    restarted.runtime.as_mut().unwrap().boot_id = Some(replacement_boot);
    assert!(matches!(
        cancelled_pause_snapshot(&restarted, &rollback, at),
        Err(SandboxStoreError::Conflict)
    ));
}
