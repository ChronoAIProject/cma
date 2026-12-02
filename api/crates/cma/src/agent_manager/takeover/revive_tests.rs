use super::*;

#[test]
fn suspended_revive_requires_the_fresh_boot_on_the_retained_home() {
    let (mut ctx, parent) = prepared();
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap()
        .identity()
        .unwrap();
    let handle = parent.runtime.as_ref().unwrap().runtime_id.clone();
    ctx.lease = ActiveOpLease::successor(
        Some(&ctx.lease),
        "same-image-revive".into(),
        MajorOpKind::ReviveSandbox,
        "manager".into(),
        1_000,
    )
    .unwrap();
    ctx.runtime_generation = 2;
    ctx.quiescence_target = QuiescenceTarget::RetainedRuntime {
        runtime_id: handle.clone(),
        boot_id: ORIGINAL_BOOT.into(),
        home_identity: home.clone(),
    };

    assert!(ReceiverTarget::revive_replacement(
        &ctx,
        handle.clone(),
        ORIGINAL_BOOT.into(),
        home.clone()
    )
    .is_none());
    assert!(ReceiverTarget::revive_replacement(
        &ctx,
        handle.clone(),
        REPLACEMENT_BOOT.into(),
        "other-home".into()
    )
    .is_none());
    let target =
        ReceiverTarget::revive_replacement(&ctx, handle, REPLACEMENT_BOOT.into(), home).unwrap();
    let grant = ReceiverGrant {
        target,
        write_fence: ctx.lease.op_fence,
        until: Instant::now() + Duration::from_secs(3),
    };
    assert!(CustodyRequest::Operation(&ctx).matches(&grant));
    assert_eq!(grant.target.runtime.generation, 2);
    assert_eq!(grant.target.runtime.boot_id, REPLACEMENT_BOOT);

    ctx.lease.phase = OpExecPhase::FencingRollback;
    assert!(!CustodyRequest::Operation(&ctx).matches(&grant));
}

#[test]
fn idle_reopen_matches_the_admitted_boot_and_current_home() {
    use layer2_core::sandbox::{
        RetainedReopenAccepted, RetainedReopenProof, RetainedReopenReceipt, SandboxHomeRecovery,
        TypedFailure,
    };

    let (mut ctx, mut parent) = prepared();
    let QuiescenceTarget::Allocation { allocation_id, .. } = &mut ctx.quiescence_target else {
        panic!("expected retained allocation authority")
    };
    *allocation_id = parent.id.to_string();
    ctx.lease = ActiveOpLease::successor(
        Some(&ctx.lease),
        "retained-reopen".into(),
        MajorOpKind::ReviveSandbox,
        "manager".into(),
        1_000,
    )
    .unwrap();
    parent.status = SandboxStatus::Reviving;
    parent.hydrate_operation_lease(Some(ctx.lease.clone()));
    let home = parent
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    parent.lifecycle.home_recovery = Some(Box::new(SandboxHomeRecovery {
        home_identity: home.identity().unwrap(),
        source_generation: ctx.runtime_generation,
        resume_pause: None,
    }));
    parent.revision = 2;
    parent.validate().unwrap();

    let mut receipt = RetainedReopenReceipt {
        version: 1,
        owner: parent.owner.clone(),
        sandbox_id: parent.id.clone(),
        expected_revision: 1,
        key_sha256: "a".repeat(64),
        snapshot_sha256: "b".repeat(64),
        result_sha256: "c".repeat(64),
        original_failure: TypedFailure {
            class: "runtime_lost".into(),
            detail: "fixture".into(),
        },
        proof: RetainedReopenProof {
            expected_runtime: parent.runtime.clone().unwrap(),
            observed_boot: ORIGINAL_BOOT.into(),
            home_identity: home.identity().unwrap(),
            provider_plan: serde_json::Value::Null,
            provider_plan_sha256: "d".repeat(64),
            histories: Vec::new(),
        },
        accepted: RetainedReopenAccepted {
            operation_id: ctx.lease.op_id.clone(),
            revision: 2,
            accepted_at: parent.created_at.clone(),
        },
    };

    let target = ReceiverTarget::idle_reopen(&ctx, &parent, &receipt).unwrap();
    assert_eq!(target.epoch, ctx.owner_epoch);
    assert_eq!(target.runtime.boot_id, ORIGINAL_BOOT);
    assert_eq!(target.runtime.home_identity, receipt.proof.home_identity);
    let mut earlier = receipt.clone();
    earlier.accepted.operation_id = "earlier-idle-reopen".into();
    assert!(ReceiverTarget::idle_reopen(&ctx, &parent, &earlier).is_none());
    receipt.proof.observed_boot = REPLACEMENT_BOOT.into();
    assert!(ReceiverTarget::idle_reopen(&ctx, &parent, &receipt).is_none());
    parent.runtime = None;
    assert!(ReceiverTarget::idle_reopen(&ctx, &parent, &receipt).is_none());
}
