use super::*;

#[test]
fn revive_replacement_refuses_missing_identity_and_agent_slot_authority() {
    let (mut ctx, _) = prepared();
    ctx.lease = ActiveOpLease::successor(
        Some(&ctx.lease),
        "allocation-revive".into(),
        MajorOpKind::ReviveSandbox,
        "manager".into(),
        1_000,
    )
    .unwrap();
    ctx.runtime_generation = 2;
    assert!(matches!(
        ctx.quiescence_target,
        QuiescenceTarget::Allocation { .. }
    ));
    assert!(ReceiverTarget::matches_revive_replacement(
        &ctx,
        "runtime",
        REPLACEMENT_BOOT,
        "home"
    ));
    for (runtime, boot, home) in [
        ("", REPLACEMENT_BOOT, "home"),
        ("runtime", "", "home"),
        ("runtime", REPLACEMENT_BOOT, ""),
    ] {
        assert!(!ReceiverTarget::matches_revive_replacement(
            &ctx, runtime, boot, home
        ));
    }
    ctx.runtime_generation = 0;
    assert!(!ReceiverTarget::matches_revive_replacement(
        &ctx,
        "runtime",
        REPLACEMENT_BOOT,
        "home"
    ));
    ctx.runtime_generation = 2;
    ctx.quiescence_target = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".into(),
        boot_id: ORIGINAL_BOOT.into(),
        slot: "slot".into(),
        authority_fence: 1,
    };
    assert!(!ReceiverTarget::matches_revive_replacement(
        &ctx,
        "runtime",
        REPLACEMENT_BOOT,
        "home"
    ));
}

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
    let scope = WorkScope {
        member_instance_id: "manager",
        protocol: PROTOCOL_VERSION,
        buckets: &[],
        placement_revision: 1,
    };
    assert!(CustodyRequest::Operation(&ctx).matches(&scope, &grant));
    assert_eq!(grant.target.runtime.generation, 2);
    assert_eq!(grant.target.runtime.boot_id, REPLACEMENT_BOOT);

    ctx.lease.phase = OpExecPhase::FencingRollback;
    assert!(!CustodyRequest::Operation(&ctx).matches(&scope, &grant));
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

    let target =
        ReceiverTarget::idle_reopen(&ctx, &TakeoverParent(&parent), reopen_receipt(&receipt))
            .unwrap();
    assert_eq!(target.epoch, ctx.owner_epoch);
    assert_eq!(target.runtime.boot_id, ORIGINAL_BOOT);
    assert_eq!(target.runtime.home_identity, receipt.proof.home_identity);
    receipt.accepted.operation_id = "different-reopen".into();
    assert!(
        ReceiverTarget::idle_reopen(&ctx, &TakeoverParent(&parent), reopen_receipt(&receipt))
            .is_none()
    );
    receipt.accepted.operation_id = ctx.lease.op_id.clone();

    let mut different_lease = ctx.lease.clone();
    different_lease.lease_until_ms += 1;
    parent.hydrate_operation_lease(Some(different_lease));
    assert!(
        ReceiverTarget::idle_reopen(&ctx, &TakeoverParent(&parent), reopen_receipt(&receipt))
            .is_none()
    );
    parent.hydrate_operation_lease(Some(ctx.lease.clone()));

    receipt.proof.expected_runtime.provision_generation = Some(ctx.runtime_generation + 1);
    assert!(
        ReceiverTarget::idle_reopen(&ctx, &TakeoverParent(&parent), reopen_receipt(&receipt))
            .is_none()
    );
    receipt.proof.expected_runtime.provision_generation = Some(ctx.runtime_generation);
    assert!(
        ReceiverTarget::idle_reopen(&ctx, &TakeoverParent(&parent), reopen_receipt(&receipt))
            .is_some()
    );

    receipt.proof.observed_boot = REPLACEMENT_BOOT.into();
    assert!(
        ReceiverTarget::idle_reopen(&ctx, &TakeoverParent(&parent), reopen_receipt(&receipt))
            .is_none()
    );
    parent.runtime = None;
    assert!(
        ReceiverTarget::idle_reopen(&ctx, &TakeoverParent(&parent), reopen_receipt(&receipt))
            .is_none()
    );
}
