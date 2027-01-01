use super::image_update_batch::held;
use super::image_update_permits::{
    conflicts, corrupt, finality, leg, original, recovery, row, sandbox, target, unavailable, READS,
};
use super::retained_revive_readback::{unreachable_session, unreachable_store};
use super::sandbox_operation_completion::{fenced, update};
use cma_core_store::guarded::lifecycle_admission_filter;
use cma_core_store::sandbox_transactions::image_update_recovery::{
    proposed_return, recovery_quiescence_filter, stored_return, unpublished_source_open,
};
use cma_core_store::sandbox_transactions::image_update_recovery_rules::{
    anchor_rollback_deadline_ms, image_return_admitted, return_with_original, returns_image,
    unpublished_claim, unpublished_source_admitted, RecordedClaim, ReturnRefusal,
    UnpublishedSource,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::work_schema::numbered_phase::operation_phase_filter;
use cma_operation_runner::fenced_timeout::{
    OperationContext, ProviderObjectVersion, QuiescenceTarget,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::SandboxId;
use mongodb::bson::{self, doc};

/// The rotating Sandbox with an unpublished source that this update admitted.
fn unpublished(ctx: &OperationContext) -> Sandbox {
    let mut sandbox = sandbox(ctx);
    let state = recovery(ctx, &sandbox);
    sandbox.lifecycle.unpublished_recovery = Some(Box::new(state));
    sandbox
}

/// The claim that the Home of this Sandbox still holds.
fn held_claim(sandbox: &Sandbox) -> ProviderObjectVersion {
    let home = sandbox.lifecycle.home.as_ref().unwrap();
    let claim = home.retained_native_claim().unwrap();
    ProviderObjectVersion {
        uid: claim.uid.clone(),
        resource_version: claim.resource_version.clone(),
    }
}

#[test]
fn only_the_named_update_ends_its_source() {
    let ctx = update(OpExecPhase::Executing);
    let current = sandbox(&ctx);
    let revision = doc! {"revision": 3_i64};
    let mut own = ctx.clone();
    own.sandbox_id = current.id.clone();
    let phase = operation_phase_filter("rotating", &own, OpExecPhase::Executing, true).unwrap();
    let expected = lifecycle_admission_filter(
        current.id.as_str(),
        Some(own.lease.op_fence),
        "rotating",
        doc! {"$and": [
            &revision,
            phase,
            {"$expr": {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]}},
        ]},
    );
    assert_eq!(
        recovery_quiescence_filter(&own, &current, revision.clone()).ok(),
        expected.ok()
    );
    let changes: [fn(&mut OperationContext); 4] = [
        |ctx| ctx.sandbox_id = SandboxId("another".into()),
        |ctx| ctx.lease.op_kind = MajorOpKind::ReviveSandbox,
        |ctx| ctx.lease.phase = OpExecPhase::FencingRollback,
        |ctx| ctx.lease.op_fence += 1,
    ];
    for change in changes {
        let mut other = own.clone();
        change(&mut other);
        assert_eq!(
            recovery_quiescence_filter(&other, &current, revision.clone()),
            Err(SandboxStoreError::Conflict)
        );
    }
    let mut released = current.clone();
    released.hydrate_operation_lease(None);
    assert_eq!(
        recovery_quiescence_filter(&own, &released, revision),
        Err(SandboxStoreError::Conflict)
    );
}

#[test]
fn only_an_uncontrolled_claim_is_open() {
    let version = |uid: &str| ProviderObjectVersion {
        uid: uid.into(),
        resource_version: "11".into(),
    };
    let allocation = |claim, controller| QuiescenceTarget::Allocation {
        allocation_id: "sandbox".into(),
        claim,
        controller,
    };
    let open =
        |kind, target: &QuiescenceTarget| unpublished_claim(kind, target, "sandbox").cloned();
    let update = MajorOpKind::UpdateSandboxImage;
    let own = allocation(Some(version("claim")), None);
    assert_eq!(open(update, &own), Some(version("claim")));
    assert_eq!(unpublished_claim(update, &own, "another"), None);
    assert_eq!(open(MajorOpKind::ReviveSandbox, &own), None);
    let controlled = allocation(Some(version("claim")), Some(version("controller")));
    let retained = QuiescenceTarget::RetainedRuntime {
        runtime_id: "sandbox".into(),
        boot_id: "boot".into(),
        home_identity: "home".into(),
    };
    for closed in [allocation(None, None), controlled, retained] {
        assert_eq!(open(update, &closed), None);
    }
}

#[test]
fn an_unpublished_source_needs_one_claim() {
    let recorded = |uid, request, name, sandbox_name| RecordedClaim {
        uid,
        request,
        name,
        sandbox_name,
    };
    let own = || recorded("uid", &1, "claim", Some("sandbox"));
    let source = |authority| UnpublishedSource {
        recovery_operation: "update",
        has_runtime: false,
        claim: own(),
        claim_version: "11",
        authority,
    };
    let version = |uid: &str, resource_version: &str| ProviderObjectVersion {
        uid: uid.into(),
        resource_version: resource_version.into(),
    };
    let judge = |source: Option<UnpublishedSource<'_, i32>>, claim: &ProviderObjectVersion| {
        let same = |left: &i32, right: &i32| left == right;
        unpublished_source_admitted(
            source.as_ref(),
            "update",
            claim,
            || true,
            || true,
            same,
            || true,
        )
    };
    let held = version("uid", "11");
    assert!(judge(Some(source(own())), &held));
    assert!(!judge(None, &held));
    for authority in [
        recorded("another", &1, "claim", Some("sandbox")),
        recorded("uid", &2, "claim", Some("sandbox")),
        recorded("uid", &1, "another", Some("sandbox")),
        recorded("uid", &1, "claim", Some("another")),
        recorded("uid", &1, "claim", None),
    ] {
        assert!(!judge(Some(source(authority)), &held));
    }
    for claim in [
        version("another", "11"),
        version("uid", "12"),
        version("", "11"),
        version("uid", ""),
    ] {
        assert!(!judge(Some(source(own())), &claim));
    }
    let mut empty = source(recorded("", &1, "claim", Some("sandbox")));
    empty.claim.uid = "";
    assert!(!judge(Some(empty), &version("", "11")));

    let ctx = update(OpExecPhase::Executing);
    let row = unpublished(&ctx);
    let claim = held_claim(&row);
    let open = |sandbox: &Sandbox| {
        unpublished_source_open(sandbox, &target(&ctx), &ctx.lease.op_id, &claim)
    };
    assert!(open(&row));
    let changes: [fn(&mut Sandbox); 8] = [
        |row| row.runtime = Some(original()),
        |row| row.lifecycle.unpublished_recovery = None,
        |row| row.lifecycle.home = None,
        |row| row.lifecycle.home.as_mut().unwrap().receipt = None,
        |row| row.lifecycle.suspended_runtime = None,
        |row| row.lifecycle.suspended_runtime.as_mut().unwrap().bound_at = "later".into(),
        |row| row.hydrate_operation_lease(None),
        |row| {
            let state = row.lifecycle.unpublished_recovery.as_mut().unwrap();
            state.proof.home_identity = "another".into();
        },
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut other = unpublished(&ctx);
        change(&mut other);
        assert!(!open(&other), "{index}");
    }
    assert!(!unpublished_source_open(
        &row,
        &target(&ctx),
        "another",
        &claim
    ));
}

#[test]
fn only_a_rollback_returns_the_image() {
    let update = MajorOpKind::UpdateSandboxImage;
    assert!(returns_image(update, OpExecPhase::FencingRollback));
    assert!(!returns_image(update, OpExecPhase::Executing));
    for kind in [MajorOpKind::ReviveSandbox, MajorOpKind::PauseSandbox] {
        assert!(!returns_image(kind, OpExecPhase::FencingRollback));
    }
}

#[test]
fn a_return_ends_before_its_update() {
    let end = anchor_rollback_deadline_ms;
    // The last millisecond with the full window, and the first without it.
    assert_eq!(end(1_045_000, 1_120_000), Some(1_105_000));
    assert_eq!(end(1_045_001, 1_120_000), Some(1_105_000));
    assert_eq!(end(1_044_999, 1_120_000), Some(1_104_999));
    for short in [1, 14_999, 15_000, 15_001] {
        assert_eq!(end(1, short), Some(1));
    }
    assert_eq!(end(1, 15_002), Some(2));
    for (now, deadline) in [(0, 1), (-1, 1), (1, 0), (1, -1), (i64::MIN, i64::MIN)] {
        assert_eq!(end(now, deadline), None);
    }
    assert_eq!(end(i64::MAX - 60_000, i64::MAX), Some(i64::MAX - 15_000));
    assert_eq!(end(i64::MAX - 59_999, i64::MAX), None);
}

#[test]
fn bounds_anchor_leg_by_both_sixty_seconds_and_remaining_update_budget() {
    let admitted_at = 1_000_000;
    let lease_deadline = admitted_at + 120_000;
    // Prompt target exit at +10 s gets the full 60 s anchor window (within 105 s cap).
    assert_eq!(
        anchor_rollback_deadline_ms(admitted_at + 10_000, lease_deadline),
        Some(admitted_at + 70_000)
    );
    // Late refusal at +80 s is capped to lease_deadline - 15 s (25 s anchor + 15 s cleanup).
    assert_eq!(
        anchor_rollback_deadline_ms(admitted_at + 80_000, lease_deadline),
        Some(admitted_at + 105_000)
    );
    // Very late refusal past the reserve leaves no positive remaining anchor window (> 0).
    let expired = anchor_rollback_deadline_ms(admitted_at + 115_000, lease_deadline).unwrap();
    assert!(expired > 0 && expired <= admitted_at + 115_000);
    // Non-positive timestamps are rejected.
    assert_eq!(anchor_rollback_deadline_ms(0, lease_deadline), None);
    assert_eq!(anchor_rollback_deadline_ms(admitted_at, 0), None);
}

#[test]
fn a_return_follows_the_ended_target() {
    let mut ctx = update(OpExecPhase::FencingRollback);
    ctx.lease.deadline_at_ms = 1_120_000;
    let reads = held(sandbox(&ctx));
    let ended = || finality(&ctx, 6);
    let mut stored = row(&ctx);
    let mut proposed = leg(&ctx);
    proposed.deadline_at_ms = 1_060_000;
    let read = |row: &_, end, now_ms| proposed_return(reads, &ctx, row, end, now_ms);
    let first = read(&stored, ended(), 1_000_000);
    assert_eq!(first.ok(), Some((proposed.clone(), None)));
    let mut open = ended();
    open.suspended_generation = 5;
    assert!(conflicts(read(&stored, open, 1_000_000)));
    assert!(conflicts(read(&stored, ended(), 0)));
    let earlier = bson::serialize_to_bson(&leg(&ctx)).unwrap();
    stored.insert("op_image_update_rollback", earlier);
    let again = read(&stored, ended(), 1_000_000);
    assert_eq!(again.ok(), Some((proposed, Some(leg(&ctx)))));
    stored.insert("op_image_update_rollback", "return");
    assert!(corrupt(read(&stored, ended(), 1_000_000)).is_some());
    // An unread clock is refused before the stored return is decoded.
    assert!(conflicts(read(&stored, ended(), 0)));
}

#[test]
fn a_return_needs_its_original_generation() {
    let ctx = update(OpExecPhase::FencingRollback);
    let reads = held(sandbox(&ctx));
    let mut stored = row(&ctx);
    let read = |row: &_| stored_return(reads, &ctx, row);
    assert_eq!(read(&stored).ok(), Some(None));
    let earlier = bson::serialize_to_bson(&leg(&ctx)).unwrap();
    stored.insert("op_image_update_rollback", earlier);
    assert_eq!(read(&stored).ok(), Some(Some(leg(&ctx))));
    let mut unnamed = target(&ctx);
    unnamed.original.provision_generation = None;
    let unnamed = bson::serialize_to_bson(&unnamed).unwrap();
    stored.insert("op_image_update_target", unnamed);
    assert_eq!(
        corrupt(read(&stored)).as_deref(),
        Some("image rollback lost its original generation")
    );
    // Without a recorded return it is corrupt too, and the Sandbox is never decoded.
    stored.remove("op_image_update_rollback");
    assert_eq!(
        corrupt(stored_return(READS, &ctx, &stored)).as_deref(),
        Some("image rollback lost its original generation")
    );
    for (generation, leg) in [(0, Some(7)), (6, Some(7)), (6, None)] {
        let read = || Ok::<_, u8>(leg);
        assert_eq!(return_with_original(Some(generation), read), Ok(leg));
        let refused = return_with_original(Some(generation), || Err::<Option<i32>, _>(3));
        assert_eq!(refused, Err(ReturnRefusal::Unread(3)));
    }
    let unread = || -> Result<Option<i32>, u8> { panic!("no return was read") };
    assert_eq!(
        return_with_original(None, unread),
        Err(ReturnRefusal::LostOriginal)
    );
}

#[tokio::test]
async fn another_operation_reads_no_return() {
    let (_, store, mut session) = unreachable_session().await;
    let back = update(OpExecPhase::FencingRollback);
    let proof = fenced(&back);
    let forward = update(OpExecPhase::Executing);
    let mut revive = back.clone();
    revive.lease.op_kind = MajorOpKind::ReviveSandbox;
    let mut attempt = back.clone();
    attempt.runtime_generation += 1;
    for refused in [&forward, &revive] {
        let read = store.read_anchored_image_rollback(READS, refused);
        assert_eq!(read.await, Err(SandboxStoreError::Conflict));
    }
    // The proof of another attempt reserves nothing.
    for refused in [&forward, &revive, &attempt] {
        let end = finality(&back, 6);
        let written = store
            .image_update_return_in(READS, &mut session, refused, &proof, end, 1)
            .await;
        assert!(conflicts(written));
    }
    let end = finality(&back, 6);
    let written = store
        .image_update_return_in(READS, &mut session, &back, &proof, end, 1)
        .await;
    assert!(matches!(written, Err(ApplyError::Driver(_))));
    // A target without its own claim is refused before any read.
    let unclaimed = store.admits_unpublished_image_update_provider(READS, &forward);
    assert_eq!(unclaimed.await, Ok(false));
}

#[tokio::test]
async fn an_unanswered_return_is_unavailable() {
    let store = unreachable_store().await;
    let back = update(OpExecPhase::FencingRollback);
    assert!(unavailable(store.server_time_ms().await));
    let read = store.read_anchored_image_rollback(READS, &back);
    assert!(unavailable(read.await));
    let (proof, end) = (fenced(&back), finality(&back, 6));
    let reserved = store.reserve_anchored_image_rollback(READS, &back, &proof, end);
    assert!(unavailable(reserved.await));
    let mut forward = update(OpExecPhase::Executing);
    forward.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: forward.sandbox_id.as_str().into(),
        claim: Some(ProviderObjectVersion {
            uid: "claim".into(),
            resource_version: "11".into(),
        }),
        controller: None,
    };
    let admitted = store.admits_unpublished_image_update_provider(READS, &forward);
    assert!(unavailable(admitted.await));
}

#[test]
fn a_return_needs_its_rollback_and_its_ended_target() {
    let returned = |phase, ended| {
        let mut compared = 0;
        let admitted = image_return_admitted(MajorOpKind::UpdateSandboxImage, phase, || {
            compared += 1;
            ended
        });
        (admitted, compared)
    };
    assert_eq!(returned(OpExecPhase::FencingRollback, true), (true, 1));
    assert_eq!(returned(OpExecPhase::FencingRollback, false), (false, 1));
    assert_eq!(returned(OpExecPhase::Executing, true), (false, 0));
}
