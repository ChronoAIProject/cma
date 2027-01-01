use super::retained_provider_readback::retained_source;
use super::retained_revive_readback::{unreachable_session, unreachable_store};
use super::sandbox_operation_completion::update;
use cma_core_store::sandbox_transactions::image_update_permit::ImageUpdateEffect;
use cma_core_store::sandbox_transactions::image_update_permit_rules::{
    later_step_begun, permit_step, permit_usable, refresh_later_fields, refresh_step, PermitStep,
    RecoveryQuiet, RefreshStep,
};
use cma_core_store::sandbox_transactions::image_update_permits::{
    before_deadline, read_permit, read_rollback, read_target, reset_permits, unchanged_permit,
    validate_permit, ImageUpdatePermit, ImageUpdateReads, ImageUpdateRollback, ImageUpdateTarget,
    ImageUpdateTargetFinality, PermitRequest,
};
use cma_core_store::sandbox_transactions::phase_write::observe_commit;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::transaction_terminal::publication::CommitOutcome;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{
    RuntimeBinding, Sandbox, SandboxRotationIdentity, SandboxStatus,
    SandboxUnpublishedRecoveryProof, SandboxUnpublishedRecoveryState,
};
use layer3_adapter::{
    RetainedStartupPolicyPredecessor, RuntimeHandle, RuntimeTransitionAction,
    RuntimeTransitionPermit,
};
use mongodb::bson::{self, doc, Bson, Document};
use std::cell::RefCell;
use std::sync::LazyLock;

pub(super) const ORIGINAL: &str = "runtime@sha256:a";
const TARGET: &str = "runtime@sha256:b";
const EFFECTS: [ImageUpdateEffect; 6] = [
    ImageUpdateEffect::SuspendOriginal,
    ImageUpdateEffect::SuspendRollbackSource,
    ImageUpdateEffect::StartTarget,
    ImageUpdateEffect::SuspendTarget,
    ImageUpdateEffect::StartAnchor,
    ImageUpdateEffect::SuspendAnchor,
];

/// No Sandbox row is read through these.
pub(super) const READS: ImageUpdateReads = ImageUpdateReads {
    decode_sandbox: |_| panic!("no Sandbox row was read"),
    immutable_image: |image| image.contains("@sha256:"),
};

pub(super) fn original() -> RuntimeBinding {
    RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "runtime".into(),
        runtime_version: ORIGINAL.into(),
        provision_generation: Some(6),
        bound_at: "2026-01-01T00:00:00Z".into(),
    }
}

pub(super) fn target(ctx: &OperationContext) -> ImageUpdateTarget {
    ImageUpdateTarget {
        request_id: "request".into(),
        operation_id: ctx.lease.op_id.clone(),
        origin_fence: ctx.lease.originating_fence(),
        target_image: TARGET.into(),
        original: original(),
        generation: ctx.runtime_generation,
    }
}

pub(super) fn row(ctx: &OperationContext) -> Document {
    doc! {
        "op_image_update_target": bson::serialize_to_bson(&target(ctx)).unwrap(),
        "rollback_image": ORIGINAL,
    }
}

/// The rotating Sandbox of this update, with its native Home.
pub(super) fn sandbox(ctx: &OperationContext) -> Sandbox {
    // Each reserved Home is a new one, so every row of a test shares this source.
    static SOURCE: LazyLock<Sandbox> = LazyLock::new(retained_source);
    let mut sandbox = SOURCE.clone();
    sandbox.status = SandboxStatus::Rotating;
    sandbox.retired_at = None;
    sandbox.runtime = None;
    sandbox.lifecycle.runtime_generation_high_water = 6;
    let source = sandbox.lifecycle.home_recovery.as_mut().unwrap();
    source.source_generation = 6;
    sandbox.lifecycle.suspended_runtime = Some(Box::new(original()));
    sandbox.hydrate_operation_lease(Some(ctx.lease.clone()));
    sandbox
}

/// A recovery without a receiver that this update admitted.
pub(super) fn recovery(
    ctx: &OperationContext,
    sandbox: &Sandbox,
) -> SandboxUnpublishedRecoveryState {
    let plan = serde_json::json!({"process": "absent"});
    let source = sandbox.lifecycle.home_recovery.as_ref().unwrap();
    SandboxUnpublishedRecoveryState {
        operation_id: ctx.lease.op_id.clone(),
        admitted_at: "2026-01-01T00:00:00Z".into(),
        identity: SandboxRotationIdentity::capture(sandbox, &[]).unwrap(),
        reserved_predecessor: None,
        proof: Box::new(SandboxUnpublishedRecoveryProof {
            sandbox_id: sandbox.id.clone(),
            runtime_id: "runtime".into(),
            runtime_generation: 6,
            reserved_provision: None,
            observed_provision_generation: None,
            home_identity: source.home_identity.clone(),
            boot_id: None,
            runtime_process_absent: true,
            requires_native_quiescence: true,
            provider_plan_sha256: SandboxUnpublishedRecoveryProof::provider_plan_digest(&plan)
                .unwrap(),
            provider_plan: plan,
            conversations: vec![],
        }),
        quiescence: None,
    }
}

pub(super) fn permit(
    ctx: &OperationContext,
    effect: ImageUpdateEffect,
    generation: u64,
) -> ImageUpdatePermit {
    ImageUpdatePermit {
        transition: RuntimeTransitionPermit {
            runtime: RuntimeHandle::new("runtime"),
            generation,
            controller_uid: "sandbox-uid".into(),
            resource_version: "11".into(),
            operation_id: ctx
                .keys()
                .supervisor_operation_key(effect.key())
                .to_string(),
            action: effect.action(),
        },
        predecessor: None,
    }
}

/// The same permit with the version that a resume replaces.
pub(super) fn resume(
    ctx: &OperationContext,
    sandbox: &Sandbox,
    effect: ImageUpdateEffect,
    generation: u64,
    image: &str,
) -> ImageUpdatePermit {
    let home = sandbox.lifecycle.home.as_ref().unwrap();
    let mut permit = permit(ctx, effect, generation);
    permit.predecessor = Some(RetainedStartupPolicyPredecessor {
        uid: "sandbox-uid".into(),
        resource_version: "11".into(),
        request_sha256: "a".repeat(64),
        home_identity: home.attachment().unwrap().identity().unwrap(),
        image: image.into(),
        generation,
        journal_recovery: false,
    });
    permit
}

pub(super) fn finality(
    ctx: &OperationContext,
    suspended_generation: u64,
) -> ImageUpdateTargetFinality {
    ImageUpdateTargetFinality {
        operation_id: ctx.lease.op_id.clone(),
        origin_fence: ctx.lease.originating_fence(),
        runtime_id: "runtime".into(),
        target_generation: 7,
        suspended_generation,
        closed_launch: None,
    }
}

pub(super) fn leg(ctx: &OperationContext) -> ImageUpdateRollback {
    ImageUpdateRollback {
        target_finality: finality(ctx, 6),
        generation: 8,
        deadline_at_ms: 50,
    }
}

pub(super) fn conflicts<T>(result: Result<T, ApplyError>) -> bool {
    matches!(result, Err(ApplyError::Domain(SandboxStoreError::Conflict)))
}

pub(super) fn corrupt<T>(result: Result<T, ApplyError>) -> Option<String> {
    match result {
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(text))) => Some(text),
        _ => None,
    }
}

#[test]
fn a_target_belongs_to_its_operation() {
    let ctx = update(OpExecPhase::Executing);
    assert_eq!(
        read_target(READS.immutable_image, &row(&ctx), &ctx),
        Ok(target(&ctx))
    );
    let invalid = Err(SandboxStoreError::Corrupt(
        "invalid admitted image update target".into(),
    ));
    let mut generation = ctx.clone();
    generation.runtime_generation += 1;
    let mut operation = ctx.clone();
    operation.lease.op_id = "another".into();
    let mut fence = ctx.clone();
    fence.lease.op_fence += 1;
    for other in [generation, operation, fence] {
        assert_eq!(
            read_target(READS.immutable_image, &row(&ctx), &other),
            invalid
        );
    }
    let changed = |change: fn(&mut Document)| {
        let mut row = row(&ctx);
        change(&mut row);
        read_target(READS.immutable_image, &row, &ctx)
    };
    let stored = |row: &mut Document, field: &str, value: Bson| {
        let target = row.get_document_mut("op_image_update_target").unwrap();
        target.insert(field, value);
    };
    let mut mutable = row(&ctx);
    stored(&mut mutable, "target_image", "runtime:latest".into());
    assert_eq!(read_target(READS.immutable_image, &mutable, &ctx), invalid);
    let mut unknown = row(&ctx);
    stored(&mut unknown, "surplus", 1_i32.into());
    assert_eq!(read_target(READS.immutable_image, &unknown, &ctx), invalid);
    for refused in [
        changed(|row| drop(row.remove("rollback_image"))),
        changed(|row| drop(row.insert("rollback_image", TARGET))),
        changed(|row| drop(row.remove("op_image_update_target"))),
        changed(|row| drop(row.insert("op_image_update_target", "target"))),
    ] {
        assert_eq!(refused, invalid);
    }
}

#[test]
fn a_recovery_replaces_the_original_generation() {
    let ctx = update(OpExecPhase::Executing);
    let mut unrecorded = target(&ctx);
    unrecorded.original.provision_generation = None;
    let settled = sandbox(&ctx);
    assert_eq!(
        target(&ctx).original_provider_generation(&settled).ok(),
        Some(6)
    );
    assert!(conflicts(unrecorded.original_provider_generation(&settled)));

    let mut open = sandbox(&ctx);
    let mut state = recovery(&ctx, &open);
    // The provider already runs a newer generation than the original names.
    state.proof.observed_provision_generation = Some(7);
    open.lifecycle.runtime_generation_high_water = 7;
    open.lifecycle.unpublished_recovery = Some(Box::new(state));
    let read = |sandbox: &Sandbox, target: &ImageUpdateTarget| {
        target.original_provider_generation(sandbox)
    };
    assert_eq!(read(&open, &target(&ctx)).ok(), Some(7));
    let mut other_operation = target(&ctx);
    other_operation.operation_id = "another".into();
    assert!(conflicts(read(&open, &other_operation)));
    let mut other_runtime = target(&ctx);
    other_runtime.original.bound_at = "2026-01-01T00:00:01Z".into();
    assert!(conflicts(read(&open, &other_runtime)));
    assert!(conflicts(read(&open, &unrecorded)));
    let state = open.lifecycle.unpublished_recovery.as_mut().unwrap();
    state.proof.requires_native_quiescence = false;
    assert!(conflicts(read(&open, &target(&ctx))));
}

#[test]
fn a_target_ends_with_its_closed_launch() {
    let ctx = update(OpExecPhase::FencingRollback);
    let target = target(&ctx);
    let launch = permit(&ctx, ImageUpdateEffect::StartTarget, 6);
    let mut started = row(&ctx);
    let field = ImageUpdateEffect::StartTarget.field();
    started.insert(field, bson::serialize_to_bson(&launch).unwrap());
    let unstarted = row(&ctx);
    let ends =
        |finality: &ImageUpdateTargetFinality, row: &Document| finality.ends(row, &target, 6).ok();
    let mut closed = finality(&ctx, 7);
    closed.closed_launch = Some(launch.transition.clone());
    assert_eq!(ends(&closed, &started), Some(true));
    assert_eq!(ends(&closed, &unstarted), Some(false));
    assert_eq!(ends(&finality(&ctx, 6), &unstarted), Some(true));
    assert_eq!(ends(&finality(&ctx, 6), &started), Some(false));
    // Without a closed launch the target itself was never the suspended one.
    assert_eq!(ends(&finality(&ctx, 7), &unstarted), Some(false));
    let mut other_launch = closed.clone();
    let recorded = other_launch.closed_launch.as_mut().unwrap();
    recorded.resource_version = "12".into();
    assert_eq!(ends(&other_launch, &started), Some(false));
    let changes: [fn(&mut ImageUpdateTargetFinality); 5] = [
        |end| end.operation_id = "another".into(),
        |end| end.origin_fence += 1,
        |end| end.runtime_id = "another".into(),
        |end| end.target_generation += 1,
        |end| end.suspended_generation = 5,
    ];
    for change in changes {
        let mut foreign = closed.clone();
        change(&mut foreign);
        assert_eq!(ends(&foreign, &started), Some(false));
    }
}

#[test]
fn a_return_repeats_only_its_recorded_end() {
    let ctx = update(OpExecPhase::FencingRollback);
    let launch = permit(&ctx, ImageUpdateEffect::StartTarget, 6).transition;
    let open = finality(&ctx, 6);
    let mut closed = finality(&ctx, 7);
    closed.closed_launch = Some(launch);
    assert!(open.is_same(&open.clone()));
    assert!(closed.is_same(&closed.clone()));
    let mut unlaunched = closed.clone();
    unlaunched.closed_launch = None;
    assert!(!closed.is_same(&unlaunched));
    assert!(!unlaunched.is_same(&closed));
    let ends: [fn(&mut ImageUpdateTargetFinality); 5] = [
        |end| end.operation_id = "another".into(),
        |end| end.origin_fence += 1,
        |end| end.runtime_id = "another".into(),
        |end| end.target_generation += 1,
        |end| end.suspended_generation -= 1,
    ];
    for change in ends {
        let mut other = closed.clone();
        change(&mut other);
        assert!(!closed.is_same(&other));
        assert_ne!(closed, other);
    }
    let launches: [fn(&mut RuntimeTransitionPermit); 6] = [
        |launch| launch.operation_id = "another".into(),
        |launch| launch.action = RuntimeTransitionAction::Suspend,
        |launch| launch.runtime.0 = "another".into(),
        |launch| launch.generation += 1,
        |launch| launch.controller_uid = "another".into(),
        |launch| launch.resource_version = "another".into(),
    ];
    for change in launches {
        let mut other = closed.clone();
        change(other.closed_launch.as_mut().unwrap());
        assert!(!closed.is_same(&other));
        assert_ne!(closed, other);
    }
}

#[test]
fn a_return_follows_the_target() {
    let ctx = update(OpExecPhase::FencingRollback);
    let (target, sandbox) = (target(&ctx), sandbox(&ctx));
    let stored = |leg: &ImageUpdateRollback| {
        let mut row = row(&ctx);
        let leg = bson::serialize_to_bson(leg).unwrap();
        row.insert("op_image_update_rollback", leg);
        read_rollback(&row, &target, &sandbox)
    };
    assert_eq!(
        read_rollback(&row(&ctx), &target, &sandbox).ok(),
        Some(None)
    );
    assert_eq!(stored(&leg(&ctx)).ok(), Some(Some(leg(&ctx))));
    let changes: [fn(&mut ImageUpdateRollback); 5] = [
        |leg| leg.generation = 7,
        |leg| leg.generation = 9,
        |leg| leg.deadline_at_ms = 0,
        |leg| leg.deadline_at_ms = -1,
        |leg| leg.target_finality.runtime_id = "another".into(),
    ];
    for change in changes {
        let mut refused = leg(&ctx);
        change(&mut refused);
        assert_eq!(
            corrupt(stored(&refused)).as_deref(),
            Some("invalid image rollback reservation")
        );
    }
    // The end of the target is judged only for the next generation.
    let mut unrecorded = target.clone();
    unrecorded.original.provision_generation = None;
    let mut row = row(&ctx);
    let mut early = leg(&ctx);
    row.insert(
        "op_image_update_rollback",
        bson::serialize_to_bson(&early).unwrap(),
    );
    assert!(conflicts(read_rollback(&row, &unrecorded, &sandbox)));
    early.generation = 7;
    row.insert(
        "op_image_update_rollback",
        bson::serialize_to_bson(&early).unwrap(),
    );
    assert!(corrupt(read_rollback(&row, &unrecorded, &sandbox)).is_some());
}

#[test]
fn each_effect_carries_its_generation() {
    use ImageUpdateEffect::*;
    let ctx = update(OpExecPhase::FencingRollback);
    let (target, sandbox, leg) = (target(&ctx), sandbox(&ctx), leg(&ctx));
    let proposed = |effect: ImageUpdateEffect, generation: u64| match effect {
        StartTarget | StartAnchor => resume(&ctx, &sandbox, effect, generation, ORIGINAL),
        _ => permit(&ctx, effect, generation),
    };
    for (effect, exact) in EFFECTS.into_iter().zip([6, 6, 6, 7, 6, 8]) {
        for generation in 5..=9 {
            let permit = proposed(effect, generation);
            let judged =
                validate_permit(&ctx, &sandbox, &target, Some(&leg), effect, Some(&permit));
            assert_eq!(judged.is_ok(), generation == exact, "{}", effect.key());
            assert!(judged.is_ok() || conflicts(judged));
        }
        let unreserved = validate_permit(&ctx, &sandbox, &target, None, effect, None);
        let returns = matches!(effect, StartAnchor | SuspendAnchor);
        assert_eq!(unreserved.is_err(), returns, "{}", effect.key());
        let mut homeless = sandbox.clone();
        homeless.lifecycle.home = None;
        let judged = validate_permit(&ctx, &homeless, &target, Some(&leg), effect, None);
        assert!(conflicts(judged));
    }
}

#[test]
fn a_resume_names_the_version_it_replaces() {
    use ImageUpdateEffect::{StartAnchor, StartTarget, SuspendOriginal};
    let ctx = update(OpExecPhase::FencingRollback);
    let (target, sandbox, mut leg) = (target(&ctx), sandbox(&ctx), leg(&ctx));
    let judge = |effect, leg: &ImageUpdateRollback, permit: &ImageUpdatePermit| {
        validate_permit(&ctx, &sandbox, &target, Some(leg), effect, Some(permit))
    };
    let exact = resume(&ctx, &sandbox, StartTarget, 6, ORIGINAL);
    assert!(judge(StartTarget, &leg, &exact).is_ok());
    let changes: [fn(&mut ImageUpdatePermit); 13] = [
        |permit| permit.predecessor = None,
        |permit| permit.predecessor.as_mut().unwrap().uid = "another".into(),
        |permit| permit.predecessor.as_mut().unwrap().resource_version = "12".into(),
        |permit| permit.predecessor.as_mut().unwrap().generation = 7,
        |permit| permit.predecessor.as_mut().unwrap().home_identity = "another".into(),
        |permit| permit.predecessor.as_mut().unwrap().image = TARGET.into(),
        |permit| permit.transition.operation_id = "another".into(),
        |permit| permit.transition.action = SuspendOriginal.action(),
        |permit| permit.transition.runtime = RuntimeHandle::new("another"),
        |permit| permit.transition.generation = 7,
        |permit| permit.transition.controller_uid = "another".into(),
        |permit| permit.transition.resource_version = "12".into(),
        |permit| permit.transition.resource_version = String::new(),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut refused = exact.clone();
        change(&mut refused);
        assert!(conflicts(judge(StartTarget, &leg, &refused)), "{index}");
    }
    let mut suspend = permit(&ctx, SuspendOriginal, 6);
    assert!(judge(SuspendOriginal, &leg, &suspend).is_ok());
    suspend.predecessor = exact.predecessor.clone();
    assert!(conflicts(judge(SuspendOriginal, &leg, &suspend)));

    // The return replaces the version of the generation that was suspended.
    for (suspended, image, other) in [(6, ORIGINAL, TARGET), (7, TARGET, ORIGINAL)] {
        leg.target_finality.suspended_generation = suspended;
        let exact = resume(&ctx, &sandbox, StartAnchor, suspended, image);
        assert!(judge(StartAnchor, &leg, &exact).is_ok());
        let wrong = resume(&ctx, &sandbox, StartAnchor, suspended, other);
        assert!(conflicts(judge(StartAnchor, &leg, &wrong)));
    }
}

#[test]
fn a_stored_permit_keeps_its_place() {
    let ctx = update(OpExecPhase::FencingRollback);
    let effect = ImageUpdateEffect::SuspendTarget;
    let (first, mut second) = (permit(&ctx, effect, 7), permit(&ctx, effect, 7));
    second.transition.resource_version = "12".into();
    let step = |stored, refreshing, proposed| {
        permit_step(stored, refreshing, proposed, |left, right| left == right)
    };
    let (one, two) = (Some(&first), Some(&second));
    assert_eq!(step(one, None, None), PermitStep::Replay);
    assert_eq!(step(one, None, one), PermitStep::Replay);
    assert_eq!(step(one, None, two), PermitStep::Supersede);
    assert_eq!(step(None, None, None), PermitStep::Absent);
    assert_eq!(step(None, None, two), PermitStep::Reserve(&second));
    assert_eq!(step(one, one, two), PermitStep::Refresh(&second));
    assert_eq!(step(one, two, two), PermitStep::Supersede);
    assert_eq!(step(None, one, two), PermitStep::Supersede);
    assert_eq!(step(one, one, None), PermitStep::Unproposed);
}

#[test]
fn only_an_open_suspend_is_refreshed() {
    use ImageUpdateEffect::*;
    let quiet = |boot: Option<u8>, quiescence: Option<u8>| Some(RecoveryQuiet { boot, quiescence });
    let target = [
        "op_image_update_rollback",
        ImageUpdateEffect::StartAnchor.field(),
    ];
    let source = [StartTarget.field(), StartAnchor.field()];
    for effect in EFFECTS {
        let own = matches!(effect, SuspendTarget);
        let open = matches!(effect, SuspendOriginal | SuspendRollbackSource);
        let expected = if own { Some(target) } else { None };
        let later = refresh_later_fields(effect, None::<u8>, quiet(None, Some(1)));
        assert_eq!(later, if open { Some(source) } else { expected });
        for (runtime, recovery) in [
            (Some(1_u8), quiet(None, Some(1))),
            (None, quiet(Some(1), Some(1))),
            (None, quiet(None, None)),
            (None, None),
        ] {
            assert_eq!(refresh_later_fields(effect, runtime, recovery), expected);
        }
    }
}

#[test]
fn one_stored_field_begins_the_later_step() {
    let (empty, text) = (Bson::Null, Bson::from("a step"));
    for stored in [&empty, &text] {
        assert!(later_step_begun([Some(stored), None]));
        assert!(later_step_begun([None, Some(stored)]));
        assert!(later_step_begun([Some(stored), Some(stored)]));
    }
    assert!(!later_step_begun([None::<&Bson>, None]));
}

#[test]
fn a_later_step_ends_the_refresh() {
    let run = |later: bool, valid: Result<(), u8>, unchanged: bool| {
        let calls = RefCell::new(Vec::new());
        let note = |name| calls.borrow_mut().push(name);
        let step = refresh_step(
            || {
                note("later");
                later
            },
            || {
                note("valid");
                valid
            },
            || {
                note("unchanged");
                unchanged
            },
        );
        (step, calls.into_inner())
    };
    let all = vec!["later", "valid", "unchanged"];
    assert_eq!(
        run(true, Err(4), true),
        (Ok(RefreshStep::Supersede), vec!["later"])
    );
    assert_eq!(run(false, Err(4), true), (Err(4), vec!["later", "valid"]));
    assert_eq!(
        run(false, Ok(()), true),
        (Ok(RefreshStep::Replay), all.clone())
    );
    assert_eq!(run(false, Ok(()), false), (Ok(RefreshStep::Replace), all));
}

#[test]
fn an_unconfirmed_permit_is_not_used() {
    let lost = || mongodb::error::Error::custom("no reply");
    assert!(permit_usable(observe_commit(&CommitOutcome::Committed)));
    for refused in [
        CommitOutcome::Unknown(lost()),
        CommitOutcome::Retry(lost()),
        CommitOutcome::Failed(lost()),
    ] {
        assert!(!permit_usable(observe_commit(&refused)));
    }
}

pub(super) fn unavailable<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Unavailable(_)))
}

#[tokio::test]
async fn only_a_rollback_reads_an_expired_launch() {
    let store = unreachable_store().await;
    let executing = update(OpExecPhase::Executing);
    let rollback = update(OpExecPhase::FencingRollback);
    for effect in EFFECTS {
        let launch = matches!(
            effect,
            ImageUpdateEffect::StartTarget | ImageUpdateEffect::StartAnchor
        );
        let early = store
            .image_update_launch_permit_for_rollback(READS, &executing, effect)
            .await;
        assert_eq!(early, Ok(Confirmed::Superseded));
        let read = store
            .image_update_launch_permit_for_rollback(READS, &rollback, effect)
            .await;
        if launch {
            assert!(unavailable(read), "{}", effect.key());
        } else {
            assert_eq!(read, Ok(Confirmed::Superseded));
        }
    }
}

#[tokio::test]
async fn an_unanswered_permit_is_unavailable() {
    let store = unreachable_store().await;
    let ctx = update(OpExecPhase::FencingRollback);
    let effect = ImageUpdateEffect::SuspendTarget;
    let proposed = permit(&ctx, effect, 7);
    for proposed in [None, Some(&proposed)] {
        let written = store.image_update_permit(READS, &ctx, effect, proposed);
        assert!(unavailable(written.await));
    }
    let refreshed =
        store.refresh_image_update_suspend_permit(READS, &ctx, effect, &proposed, &proposed);
    assert!(unavailable(refreshed.await));
}

#[tokio::test]
async fn another_operation_or_phase_reads_no_row() {
    let (_, store, mut session) = unreachable_session().await;
    let phases = [OpExecPhase::Executing, OpExecPhase::FencingRollback];
    for effect in EFFECTS {
        for phase in phases {
            let own = update(phase);
            let mut revive = own.clone();
            revive.lease.op_kind = MajorOpKind::ReviveSandbox;
            let proposed = permit(&own, effect, 7);
            for for_rollback in [false, true] {
                let request = PermitRequest {
                    effect,
                    proposed: Some(&proposed),
                    refreshing: None,
                    for_rollback,
                };
                let foreign = store
                    .image_update_permit_in(READS, &mut session, &revive, request)
                    .await;
                assert_eq!(foreign.ok(), Some(Confirmed::Superseded));
                let read = store
                    .image_update_permit_in(READS, &mut session, &own, request)
                    .await;
                let route = effect.route();
                if route.row_access_allowed(own.lease.op_kind, phase, for_rollback) {
                    assert!(matches!(read, Err(ApplyError::Driver(_))));
                } else {
                    assert_eq!(read.ok(), Some(Confirmed::Superseded));
                }
            }
        }
    }
}

#[test]
fn a_write_names_the_open_deadline() {
    assert_eq!(
        before_deadline(doc! {"_id": "sandbox"}, 50),
        doc! {"$and": [
            {"_id": "sandbox"},
            {"$expr": {"$lt": [{"$toLong": "$$NOW"}, 50_i64]}},
        ]}
    );
}

#[test]
fn a_refresh_names_the_stored_permit() {
    let field = ImageUpdateEffect::SuspendTarget.field();
    let later = ["op_image_update_rollback", "op_image_update_start_anchor"];
    let row = doc! {field: {"transition": {"generation": 7_i64}}};
    assert_eq!(
        unchanged_permit(&row, field, later).ok(),
        Some(doc! {
            "$expr": {"$eq": [
                "$op_image_update_suspend_target",
                {"$literal": {"transition": {"generation": 7_i64}}},
            ]},
            "op_image_update_rollback": {"$exists": false},
            "op_image_update_start_anchor": {"$exists": false},
        })
    );
    assert!(corrupt(unchanged_permit(&doc! {}, field, later)).is_some());
}

#[test]
fn a_new_update_clears_every_permit() {
    let cleared = reset_permits();
    assert_eq!(cleared.len(), EFFECTS.len());
    for effect in EFFECTS {
        assert_eq!(cleared.get_str(effect.field()).ok(), Some(""));
    }
}

#[test]
fn a_malformed_record_is_corrupt() {
    let ctx = update(OpExecPhase::FencingRollback);
    let (target, sandbox) = (target(&ctx), sandbox(&ctx));
    let effect = ImageUpdateEffect::StartTarget;
    let launch = resume(&ctx, &sandbox, effect, 6, ORIGINAL);
    assert_eq!(read_permit(&doc! {}, effect).ok(), Some(None));
    let exact = bson::serialize_to_document(&launch).unwrap();
    let stored = |value: Bson| doc! {effect.field(): value};
    let read = read_permit(&stored(exact.clone().into()), effect);
    assert_eq!(read.ok(), Some(Some(launch)));
    let mut surplus = exact.clone();
    surplus.insert("surplus", 1_i32);
    let mut incomplete = exact;
    incomplete.remove("transition");
    for value in [
        surplus.into(),
        incomplete.into(),
        Bson::Null,
        "permit".into(),
    ] {
        assert!(corrupt(read_permit(&stored(value), effect)).is_some());
    }
    // A malformed launch is reported only when the recorded end agrees.
    let malformed = stored("permit".into());
    assert!(corrupt(finality(&ctx, 6).ends(&malformed, &target, 6)).is_some());
    assert_eq!(
        finality(&ctx, 5).ends(&malformed, &target, 6).ok(),
        Some(false)
    );
    let rollback = doc! {"op_image_update_rollback": "leg"};
    assert!(corrupt(read_rollback(&rollback, &target, &sandbox)).is_some());
}
