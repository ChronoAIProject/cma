use super::image_update_batch::{batch, held, store};
use super::image_update_permits::{
    conflicts, corrupt, leg, original, row, sandbox, target, ORIGINAL, READS,
};
use super::operation_phase::Unanswered;
use super::retained_revive_readback::unreachable_session;
use super::sandbox_operation_completion::{fenced, update};
use cma_core_store::notice_publication::NoticePublication;
use cma_core_store::sandbox_transactions::image_update_batch::ImageUpdateBatchDispatch;
use cma_core_store::sandbox_transactions::image_update_terminal::{
    image_update_replay, image_update_terminal_events, prepare_rollback_marker,
    record_rollback_failure, require_dispatch, rollback_failure, ImageUpdateTerminal,
    UpdateStatusCalls,
};
use cma_core_store::sandbox_transactions::image_update_terminal_rules::later_time;
use cma_core_store::sandbox_transactions::operation_phase::SandboxPhases;
use cma_core_store::sandbox_transactions::recovery_pause::{ANCHOR_DISPATCH, TARGET_DISPATCH};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_operation_runner::fenced_timeout::{OperationContext, RollbackCause};
use cma_sandbox_domain::OpExecPhase::{Executing, FencingRollback};
use layer2_core::sandbox::{
    store::SandboxStoreError, RuntimeBinding, Sandbox, SandboxEvent, SandboxEventKind,
    SandboxRecoveryPause, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState, SandboxStatus,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Bson, Document};
use std::cell::RefCell;

const AT: &str = "2026-01-01T00:00:00Z";
const LATER: &str = "2026-01-01T00:00:09Z";

/// The valid Sandbox of a running update. Its credential was not delivered yet.
pub(super) fn rotating(ctx: &OperationContext) -> Sandbox {
    let mut sandbox = sandbox(ctx);
    sandbox.credential.delivered = false;
    sandbox
}

/// One end of an image update with the row, the batch and the Sandbox that it publishes.
struct End {
    ctx: OperationContext,
    row: Document,
    current: Sandbox,
    next: Sandbox,
    sent: Option<ImageUpdateBatchDispatch>,
    receipt: String,
}

impl End {
    fn running(ctx: OperationContext, field: &str, generation: u64, image: &str) -> Self {
        let sent = batch(&ctx, generation, 'b');
        let mut row = row(&ctx);
        store(&mut row, field, &sent);
        let current = rotating(&ctx);
        let mut next = current.clone();
        next.revision += 1;
        next.status = SandboxStatus::Active;
        next.lifecycle.suspended_runtime = None;
        next.lifecycle.home_recovery = None;
        next.lifecycle.runtime_generation_high_water = generation;
        next.runtime = Some(RuntimeBinding {
            boot_id: Some(sent.receiver.boot_id.clone()),
            runtime_version: image.into(),
            provision_generation: Some(generation),
            ..original()
        });
        let (sent, receipt) = (Some(sent), "f".repeat(64));
        Self {
            ctx,
            row,
            current,
            next,
            sent,
            receipt,
        }
    }

    fn target() -> Self {
        let ctx = update(Executing);
        let image = target(&ctx).target_image;
        Self::running(ctx, TARGET_DISPATCH, 7, &image)
    }

    fn original() -> Self {
        let mut end = Self::running(update(FencingRollback), ANCHOR_DISPATCH, 8, ORIGINAL);
        store(&mut end.row, "op_image_update_rollback", &leg(&end.ctx));
        end
    }

    fn paused() -> Self {
        let mut end = Self::original();
        end.sent = None;
        end.next.status = SandboxStatus::Paused;
        end.next.runtime = None;
        end.next.lifecycle.home_recovery = end.current.lifecycle.home_recovery.clone();
        end.next.lifecycle.suspended_runtime = Some(Box::new(original()));
        end
    }

    async fn prepare(mut self) -> Result<(Document, Option<i64>), ApplyError> {
        let unanswered = Unanswered::new(None).await;
        let phases = SandboxPhases {
            store: &unanswered,
            status: "rotating",
        };
        let back = self.ctx.lease.phase == FencingRollback;
        let rollback = back.then(|| (fenced(&self.ctx), RollbackCause::Deadline));
        let publication = ImageUpdateTerminal {
            next: &mut self.next,
            dispatch: self.sent.as_ref(),
            receipt_sha256: &self.receipt,
            companions: doc! {},
            rollback,
        };
        phases
            .prepare_image_update_terminal(&READS, &self.ctx, &self.row, &self.current, publication)
            .map(|(write, deadline)| {
                (
                    write.mutation().get_document("$set").unwrap().clone(),
                    deadline,
                )
            })
    }
}

/// The value of a step that must succeed.
pub(super) fn done<T>(result: Result<T, ApplyError>) -> T {
    match result {
        Ok(value) => value,
        Err(ApplyError::Domain(error)) => panic!("{error}"),
        Err(ApplyError::Driver(error)) => panic!("{error}"),
    }
}

/// Prepare this end after one change.
async fn changed(
    mut end: End,
    change: fn(&mut End),
) -> Result<(Document, Option<i64>), ApplyError> {
    change(&mut end);
    end.prepare().await
}

#[tokio::test]
async fn each_end_publishes_its_own_runtime() {
    let result = |fields: &Document| {
        fields
            .get_document("op_image_update_result")
            .unwrap()
            .clone()
    };
    let (fields, deadline) = done(End::target().prepare().await);
    assert_eq!(deadline, None);
    assert_eq!(fields.get_i64("runtime_generation").ok(), Some(7));
    let recorded = result(&fields);
    assert_eq!(
        recorded.get_str("actual_image").unwrap(),
        recorded.get_str("target_image").unwrap()
    );
    assert_eq!(recorded.get_bool("rollback").ok(), Some(false));
    assert_eq!(recorded.get("rollback_deadline_at_ms"), Some(&Bson::Null));
    for (end, restarted) in [(End::original(), Some(50)), (End::paused(), None)] {
        let (fields, deadline) = done(end.prepare().await);
        assert_eq!(deadline, restarted);
        assert_eq!(fields.get_str("runtime_image").ok(), Some(ORIGINAL));
        assert_eq!(fields.get_i64("runtime_generation").ok(), Some(8));
        let recorded = result(&fields);
        assert_eq!(recorded.get_bool("rollback").ok(), Some(true));
        assert_eq!(recorded.get_i64("rollback_deadline_at_ms").ok(), Some(50));
    }
    // A finished update does not pause, and no end fails its Sandbox.
    let pauses: fn(&mut End) = |end| end.next.status = SandboxStatus::Paused;
    assert!(conflicts(changed(End::target(), pauses).await));
    let fails: fn(&mut End) = |end| end.next.status = SandboxStatus::Failed;
    assert!(conflicts(changed(End::original(), fails).await));
}

#[tokio::test]
async fn only_the_next_revision_ends_an_update() {
    let changes: [fn(&mut End); 8] = [
        |end| end.receipt = "F".repeat(64),
        |end| end.receipt.truncate(63),
        |end| end.next.id = SandboxId("another".into()),
        |end| end.next.owner = SubjectId("another".into()),
        |end| end.next.lifecycle.home = None,
        |end| end.next.revision -= 1,
        |end| end.next.revision += 1,
        |end| {
            end.current.revision = u64::MAX;
            end.next.revision = 0;
        },
    ];
    for change in changes {
        assert!(conflicts(changed(End::target(), change).await));
    }
    // A malformed target is reported before the published row is judged.
    let result = changed(End::target(), |end| {
        end.receipt.clear();
        end.row.remove("op_image_update_target");
    });
    let text = corrupt(result.await);
    assert_eq!(
        text.as_deref(),
        Some("invalid admitted image update target")
    );
}

#[test]
fn only_the_stored_batch_ends_its_leg() {
    let end = End::target();
    let sent = end.sent.as_ref();
    let taken = require_dispatch(&end.row, TARGET_DISPATCH, sent);
    assert_eq!(taken.ok(), end.sent);
    let other = batch(&end.ctx, 7, 'c');
    for used in [None, Some(&other)] {
        assert!(conflicts(require_dispatch(&end.row, TARGET_DISPATCH, used)));
    }
    assert!(conflicts(require_dispatch(&end.row, ANCHOR_DISPATCH, sent)));
}

#[tokio::test]
async fn an_active_end_runs_at_its_receiver() {
    fn runtime(end: &mut End) -> &mut RuntimeBinding {
        end.next.runtime.as_mut().unwrap()
    }
    let changes: [fn(&mut End); 7] = [
        |end| end.next.runtime = None,
        |end| runtime(end).runtime_id = "another".into(),
        |end| runtime(end).runtime_version = "another".into(),
        |end| runtime(end).provision_generation = None,
        |end| runtime(end).provision_generation = Some(9),
        |end| runtime(end).boot_id = None,
        |end| runtime(end).boot_id = Some("c".repeat(32)),
    ];
    for change in changes {
        assert!(conflicts(changed(End::target(), change).await));
        assert!(conflicts(changed(End::original(), change).await));
    }
    // The batch went to a receiver of another generation.
    let late: fn(&mut End) = |end| {
        let sent = batch(&end.ctx, 9, 'b');
        store(&mut end.row, TARGET_DISPATCH, &sent);
        end.sent = Some(sent);
    };
    assert!(conflicts(changed(End::target(), late).await));
}

#[tokio::test]
async fn a_paused_end_keeps_the_original() {
    fn kept(end: &mut End) -> &mut RuntimeBinding {
        end.next.lifecycle.suspended_runtime.as_mut().unwrap()
    }
    let changes: [fn(&mut End); 5] = [
        |end| end.sent = Some(batch(&end.ctx, 8, 'b')),
        |end| end.next.runtime = Some(original()),
        |end| end.next.lifecycle.suspended_runtime = None,
        |end| kept(end).runtime_id = "another".into(),
        |end| kept(end).runtime_version = "another".into(),
    ];
    for change in changes {
        assert!(conflicts(changed(End::paused(), change).await));
    }
    // Without a reserved return there is no end to judge.
    let unreserved: fn(&mut End) = |end| {
        end.row.remove("op_image_update_rollback");
    };
    assert!(conflicts(changed(End::paused(), unreserved).await));
}

#[tokio::test]
async fn an_end_leaves_no_update_behind() {
    let changes: [fn(&mut End); 2] = [
        |end| end.next.lifecycle.runtime_generation_high_water -= 1,
        |end| end.next.lifecycle.runtime_generation_high_water += 1,
    ];
    for change in changes {
        assert!(conflicts(changed(End::target(), change).await));
        assert!(conflicts(changed(End::paused(), change).await));
    }
}

/// A Sandbox whose update to this target was started and is still open.
fn updating(target: &str) -> Sandbox {
    let mut sandbox = rotating(&update(Executing));
    sandbox.updated_at = LATER.into();
    sandbox.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: AT.into(),
        observed_version: target.into(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: target.into(),
            requested_at: AT.into(),
            automatic: false,
            started_at: Some(AT.into()),
            completed_at: None,
            failed_at: None,
            failure: None,
            retained_transition: None,
        }),
    });
    sandbox
}

#[test]
fn only_the_open_request_of_the_target_fails() {
    fn request(sandbox: &mut Sandbox) -> &mut SandboxRuntimeUpdateRequest {
        let state = sandbox.lifecycle.runtime_update.as_mut().unwrap();
        state.request.as_mut().unwrap()
    }
    let fail = |sandbox: &mut Sandbox| {
        record_rollback_failure(sandbox, "target", "restored", RollbackCause::Deadline);
    };
    let mut open = updating("target");
    fail(&mut open);
    let state = open.lifecycle.runtime_update.as_ref().unwrap();
    assert_eq!(state.observed_version, "restored");
    let failure = request(&mut open).failure.clone();
    assert_eq!(failure, Some(rollback_failure(RollbackCause::Deadline)));
    assert_eq!(request(&mut open).failed_at.as_deref(), Some(LATER));
    // A failure that was already recorded keeps its reason.
    let mut parked = updating("target");
    let refused = rollback_failure(RollbackCause::EffectRefused);
    request(&mut parked).failure = Some(refused.clone());
    fail(&mut parked);
    assert_eq!(request(&mut parked).failure, Some(refused));
    let changes: [fn(&mut Sandbox); 6] = [
        |sandbox| sandbox.lifecycle.runtime_update = None,
        |sandbox| sandbox.lifecycle.runtime_update.as_mut().unwrap().request = None,
        |sandbox| request(sandbox).target_version = "another".into(),
        |sandbox| request(sandbox).started_at = None,
        |sandbox| request(sandbox).completed_at = Some(AT.into()),
        |sandbox| request(sandbox).failed_at = Some(AT.into()),
    ];
    for change in changes {
        let mut kept = updating("target");
        change(&mut kept);
        let before = kept.clone();
        fail(&mut kept);
        assert_eq!(kept, before);
    }
}

#[test]
fn only_a_passed_deadline_reads_as_a_timeout() {
    let class = |cause| rollback_failure(cause).class;
    assert_eq!(class(RollbackCause::Deadline), "runtime_update_failed");
    for cause in [
        RollbackCause::EffectRefused,
        RollbackCause::CreateCredentialExpiry,
    ] {
        assert_eq!(class(cause), "terminal_validation");
    }
}

#[test]
fn a_parked_update_records_the_later_time() {
    let times = [
        "",
        "2026-12-31T23:59:59Z",
        "2027-01-01T00:00:00.5Z",
        "2027-01-01T00:00:00Z",
        "2027-01-01T00:00:00Z+",
        "9999-01-01T00:00:00Z",
    ];
    for (position, observed) in times.into_iter().enumerate() {
        for (stored_position, stored) in times.into_iter().enumerate() {
            let later = times[position.max(stored_position)];
            assert_eq!(later_time(observed, stored), later);
            assert_eq!(later, observed.max(stored));
        }
    }
}

#[test]
fn a_parked_update_keeps_its_first_failure() {
    let ctx = update(Executing);
    let image = target(&ctx).target_image;
    let park = |sandbox: Sandbox| {
        prepare_rollback_marker(&held(sandbox), &row(&ctx), &ctx, RollbackCause::Deadline)
    };
    let failure = |sandbox: &Sandbox| {
        let request = sandbox.runtime_update_request().unwrap();
        request.failure.clone()
    };
    let parked = done(park(updating(&image))).unwrap();
    assert_eq!(
        failure(&parked),
        Some(rollback_failure(RollbackCause::Deadline))
    );
    // The time never runs backwards.
    assert!(parked.updated_at.as_str() > LATER);
    let mut ahead = updating(&image);
    ahead.updated_at = "9999-01-01T00:00:00Z".into();
    let parked = done(park(ahead)).unwrap();
    assert_eq!(parked.updated_at, "9999-01-01T00:00:00Z");
    let mut recorded = updating(&image);
    let refused = rollback_failure(RollbackCause::EffectRefused);
    let state = recorded.lifecycle.runtime_update.as_mut().unwrap();
    state.request.as_mut().unwrap().failure = Some(refused.clone());
    let parked = done(park(recorded)).unwrap();
    assert_eq!(failure(&parked), Some(refused));
    // An update to another image disagrees with the admitted target.
    assert_eq!(
        corrupt(park(updating("runtime@sha256:c"))).as_deref(),
        Some("admitted runtime update request disagrees with target")
    );
    assert_eq!(park(rotating(&ctx)).ok(), Some(None));
}

#[test]
fn emits_target_bound_rotated_event_only_on_non_rollback_activation() {
    let target = format!("localhost:5000/cma-runtime@sha256:{}", "b".repeat(64));
    let original = format!("localhost:5000/cma-runtime@sha256:{}", "a".repeat(64));

    let success = image_update_terminal_events(
        SandboxStatus::Rotating,
        SandboxStatus::Active,
        Some(&target),
        false,
    )
    .unwrap();
    assert_eq!(
        success,
        vec![
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Rotating,
                to: SandboxStatus::Active,
            },
            SandboxEventKind::Rotated {
                runtime_version: target,
            },
        ]
    );

    let rolled_active = image_update_terminal_events(
        SandboxStatus::Rotating,
        SandboxStatus::Active,
        Some(&original),
        true,
    )
    .unwrap();
    assert_eq!(
        rolled_active,
        vec![SandboxEventKind::StatusChanged {
            from: SandboxStatus::Rotating,
            to: SandboxStatus::Active,
        }]
    );

    let rolled_paused =
        image_update_terminal_events(SandboxStatus::Rotating, SandboxStatus::Paused, None, true)
            .unwrap();
    assert_eq!(
        rolled_paused,
        vec![SandboxEventKind::StatusChanged {
            from: SandboxStatus::Rotating,
            to: SandboxStatus::Paused,
        }]
    );

    assert!(image_update_terminal_events(
        SandboxStatus::Rotating,
        SandboxStatus::Active,
        None,
        false,
    )
    .is_err());
    assert!(image_update_terminal_events(
        SandboxStatus::Rotating,
        SandboxStatus::Active,
        Some(""),
        false,
    )
    .is_err());
}

#[test]
fn a_replay_names_every_field_of_its_end() {
    for (phase, back, name) in [
        (Executing, false, "executing"),
        (FencingRollback, true, "fencing_rollback"),
    ] {
        let ctx = update(phase);
        let replay = image_update_replay(&ctx, SandboxStatus::Paused, "receipt", 7, back).unwrap();
        assert_eq!(replay.get_str("op_lease.phase").ok(), Some(name));
        assert_eq!(replay.get_str("op_committed_phase").ok(), Some(name));
        assert_eq!(replay.get_str("status").ok(), Some("paused"));
        assert_eq!(
            replay.get_bool("op_image_update_result.rollback").ok(),
            Some(back)
        );
        let exact = replay
            .get_document("$expr")
            .unwrap()
            .get_array("$and")
            .unwrap();
        for (field, value) in replay.iter().filter(|(field, _)| *field != "$expr") {
            let path = format!("${field}");
            let equal = doc! {"$eq": [&path, {"$literal": value.clone()}]};
            assert!(exact.contains(&Bson::from(equal)), "{field}");
            let integer = doc! {"$in": [{"$type": &path}, ["int", "long"]]};
            assert_eq!(
                exact.contains(&Bson::from(integer)),
                matches!(value, Bson::Int64(_)),
                "{field}"
            );
        }
        assert_eq!(replay.len(), 17);
    }
    let huge = image_update_replay(
        &update(Executing),
        SandboxStatus::Active,
        "receipt",
        u64::MAX,
        false,
    );
    assert!(huge.is_err());
}

#[tokio::test]
async fn a_receipt_names_the_interrupted_pause() {
    let interrupt: fn(&mut End) = |end| {
        let source = end.current.lifecycle.home_recovery.as_mut().unwrap();
        source.resume_pause = Some(SandboxRecoveryPause {
            notice: Some("notice".into()),
        });
    };
    let recorded = |result: Result<(Document, Option<i64>), ApplyError>| {
        let (fields, _) = done(result);
        fields
            .get_document("op_image_update_result")
            .unwrap()
            .clone()
    };
    let plain = recorded(End::target().prepare().await);
    assert!(!plain.contains_key("recovery_pause") && !plain.contains_key("dispatch_sha256"));
    let resumed = recorded(changed(End::target(), interrupt).await);
    assert!(resumed.contains_key("recovery_pause") && resumed.contains_key("owner_epoch"));
    assert_eq!(
        resumed.get_str("dispatch_sha256").ok(),
        Some("e".repeat(64).as_str())
    );
    assert!(!resumed.contains_key("recovery_rollback_cause"));
    let returned = recorded(changed(End::original(), interrupt).await);
    assert!(returned.contains_key("recovery_rollback_cause"));
    assert!(returned.contains_key("recovery_rollback_proof"));
    // A Paused end sent no batch, so it resumes nothing.
    let paused = recorded(changed(End::paused(), interrupt).await);
    assert!(!paused.contains_key("recovery_pause"));
}

#[tokio::test]
#[should_panic(expected = "no marker was applied")]
async fn the_usage_is_saved_before_the_first_event() {
    let unanswered = Unanswered::new(None).await;
    let phases = SandboxPhases {
        store: &unanswered,
        status: "rotating",
    };
    let (_, _, mut session) = unreachable_session().await;
    let end = End::target();
    let _ = phases
        .append_image_update_status(
            &mut session,
            &end.current,
            &end.next,
            "update",
            false,
            &unrecorded(),
        )
        .await;
}

/// No event and no notice may be written.
pub(super) fn unrecorded<S>() -> UpdateStatusCalls<S> {
    UpdateStatusCalls {
        append_event: |_, _, _, _, _| panic!("no event is written"),
        stage_notice: |_, _, _| panic!("no notice is staged"),
    }
}

thread_local! {
    /// What was recorded in the transaction, in its order.
    static RECORDED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn recorded(entry: String) {
    RECORDED.with_borrow_mut(|entries| entries.push(entry));
}

fn recording() -> UpdateStatusCalls<Unanswered> {
    UpdateStatusCalls {
        append_event: |_, _, sandbox, at, kind| {
            let name = match kind {
                SandboxEventKind::StatusChanged { .. } => "status_changed",
                SandboxEventKind::Rotated { .. } => "rotated",
                _ => panic!("an image update reports nothing else"),
            };
            recorded(format!("{sandbox} {at} {name}"));
            let event = SandboxEvent {
                sandbox_id: sandbox.clone(),
                seq: 1,
                appended_at: at,
                kind,
            };
            Box::pin(async move { Ok(event) })
        },
        stage_notice: |_, _, notice| {
            let NoticePublication::RuntimeUpdate {
                before,
                after,
                operation,
                rollback,
            } = notice
            else {
                panic!("an image update stages its own notice")
            };
            recorded(format!(
                "{operation} {rollback} {} {}",
                before.revision, after.revision
            ));
            Box::pin(async { Ok(()) })
        },
    }
}

#[tokio::test]
async fn the_notice_follows_the_last_event() {
    let store = Unanswered::saving().await;
    let phases = SandboxPhases {
        store: &store,
        status: "rotating",
    };
    let (_, _, mut session) = unreachable_session().await;
    let end = End::target();
    let (id, at) = (&end.next.id, &end.next.updated_at);
    let (before, after) = (end.current.revision, end.next.revision);
    for (rollback, image) in [(false, true), (true, false)] {
        phases
            .append_image_update_status(
                &mut session,
                &end.current,
                &end.next,
                "update",
                rollback,
                &recording(),
            )
            .await
            .unwrap();
        let mut expected = vec![format!("{id} {at} status_changed")];
        if image {
            expected.push(format!("{id} {at} rotated"));
        }
        expected.push(format!("update {rollback} {before} {after}"));
        assert_eq!(RECORDED.take(), expected);
    }
}

#[tokio::test]
async fn a_failed_event_stages_no_notice() {
    let store = Unanswered::saving().await;
    let phases = SandboxPhases {
        store: &store,
        status: "rotating",
    };
    let (_, _, mut session) = unreachable_session().await;
    let end = End::target();
    let mut calls = unrecorded();
    calls.append_event =
        |_, _, _, _, _| Box::pin(async { Err(ApplyError::Domain(SandboxStoreError::Conflict)) });
    let answer = phases
        .append_image_update_status(
            &mut session,
            &end.current,
            &end.next,
            "update",
            false,
            &calls,
        )
        .await;
    assert!(matches!(
        answer,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
}
