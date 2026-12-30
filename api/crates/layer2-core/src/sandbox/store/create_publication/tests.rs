use cma_operation_runner::fenced_timeout::{OperationResource, QuiescenceTarget};

use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
use crate::sandbox::SandboxWorkLease;

fn provisioning() -> (Sandbox, OperationContext, SandboxCredentialAuthority) {
    let mut parent = sandbox();
    parent.status = SandboxStatus::Provisioning;
    let credential = parent.credential.current.take().unwrap();
    parent.credential.delivered = false;
    parent.credential.key_generation = 0;
    parent.work.next_fence = 8;
    parent.work.attempts = 2;
    parent.work.lease = Some(SandboxWorkLease {
        holder: "fixture".into(),
        fence: 7,
        expires_at: NOW.into(),
    });
    let lease = ActiveOpLease::successor(
        None,
        "create-fixture".into(),
        MajorOpKind::ClaimPreparedSandbox,
        "fixture".into(),
        1_000,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(lease.clone()));
    let context = OperationContext {
        sandbox_id: parent.id.clone(),
        resource: OperationResource::Sandbox,
        lease,
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "fixture".into(),
            claim: None,
            controller: None,
        },
    };
    (parent, context, credential)
}

#[test]
fn success_delivers_the_generation_one_credential_and_advances_only_once() {
    let (parent, context, credential) = provisioning();
    let active = prepare_create_success(&context, &parent, &credential, NOW).unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert_eq!(active.revision, parent.revision + 1);
    assert_eq!(active.updated_at, NOW);
    assert_eq!(active.runtime, parent.runtime);
    assert_eq!(active.operation_lease(), parent.operation_lease());
    assert_eq!(active.credential.current, Some(credential.clone()));
    assert!(active.credential.delivered);
    assert_eq!(active.credential.key_generation, 1);
    assert_eq!(active.work.ready_at, NOW);
    assert_eq!(active.work.next_fence, 8);
    assert_eq!(active.work.attempts, 0);
    assert_eq!(active.work.lease, None);
    assert!(matches!(
        prepare_create_success(&context, &active, &credential, NOW),
        Err(SandboxStoreError::Conflict),
    ));
    let mut other = context;
    other.lease.phase = OpExecPhase::FencingRollback;
    assert!(matches!(
        prepare_create_success(&other, &parent, &credential, NOW),
        Err(SandboxStoreError::Conflict),
    ));
    let mut other = credential;
    other.generation = 2;
    let (_, context, _) = provisioning();
    assert!(matches!(
        prepare_create_success(&context, &parent, &other, NOW),
        Err(SandboxStoreError::Conflict),
    ));
}

#[test]
fn failure_settles_work_and_retains_each_original_diagnostic() {
    let (mut parent, _, _) = provisioning();
    let mut lease = parent.operation_lease().unwrap().clone();
    lease.phase = OpExecPhase::FencingRollback;
    parent.hydrate_operation_lease(Some(lease));
    for (cause, class, detail) in [
        (
            RollbackCause::Deadline,
            "sandbox_create_timeout",
            "Sandbox creation did not complete",
        ),
        (
            RollbackCause::EffectRefused,
            "sandbox_create_refused",
            "Sandbox creation did not complete",
        ),
        (
            RollbackCause::CreateCredentialExpiry,
            "terminal_security",
            "The managed Sandbox credential expires within the safety margin",
        ),
    ] {
        let (failed, failure) = prepare_create_failure(parent.clone(), cause, NOW).unwrap();
        assert_eq!(failed.status, SandboxStatus::Failed);
        assert_eq!(failed.revision, parent.revision + 1);
        assert_eq!(failed.updated_at, NOW);
        assert_eq!(failed.runtime, None);
        assert_eq!(failed.operation_lease(), parent.operation_lease());
        assert_eq!(failed.credential, parent.credential);
        assert_eq!(failed.work.ready_at, NOW);
        assert_eq!(failed.work.next_fence, 8);
        assert_eq!(failed.work.lease, None);
        assert_eq!(failed.work.attempts, 0);
        assert_eq!(failure.class, class);
        assert_eq!(failure.detail, detail);
        assert_eq!(failed.failure, Some(failure));
    }
}

#[test]
fn prepared_context_pins_the_owned_native_claim_and_absolute_budget() {
    let mut parent = crate::sandbox::runtime_update_test_support::native();
    parent.status = SandboxStatus::Provisioning;
    let ctx =
        initial_prepared_create_context(&parent, "fixture-owner".into(), Some(7), 1_000).unwrap();
    assert_eq!(ctx.sandbox_id, parent.id);
    assert_eq!(ctx.resource, OperationResource::Sandbox);
    assert_eq!(ctx.lease.op_id, format!("create:{}", parent.id));
    assert_eq!(ctx.lease.op_kind, MajorOpKind::ClaimPreparedSandbox);
    assert_eq!(ctx.lease.owner_member, "fixture-owner");
    assert_eq!(ctx.lease.phase, OpExecPhase::Executing);
    assert_eq!(ctx.lease.op_fence, 8);
    assert_eq!(ctx.lease.originating_fence(), 8);
    assert_eq!(ctx.lease.deadline_at_ms, 31_000);
    assert_eq!(ctx.owner_epoch, 1);
    assert_eq!(ctx.runtime_generation, 1);
    assert_eq!(ctx.attempt, 0);
    assert_eq!(
        ctx.quiescence_target,
        QuiescenceTarget::Allocation {
            allocation_id: crate::DeterministicKeyTree::runtime_allocation_name(parent.id.as_str()),
            claim: Some(
                cma_operation_runner::fenced_timeout::ProviderObjectVersion {
                    uid: "claim-uid".into(),
                    resource_version: "1".into(),
                }
            ),
            controller: None,
        },
    );
    parent.runtime.as_mut().unwrap().provision_generation = Some(2);
    assert!(matches!(
        initial_prepared_create_context(&parent, "fixture-owner".into(), Some(7), 1_000),
        Err(SandboxStoreError::Conflict),
    ));
}
