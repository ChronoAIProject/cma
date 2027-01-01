use super::image_update_permits::{
    conflicts, corrupt, leg, permit, resume, row, sandbox, target, unavailable, ORIGINAL, READS,
};
use super::retained_decisions::agent;
use super::retained_revive_readback::{unreachable_session, unreachable_store, NoRows};
use super::sandbox_operation_completion::update;
use cma_core_store::sandbox_transactions::image_update_batch::{
    launched_batch, launched_batch_from_row, participates, read_batch_dispatch, unlaunched_source,
    unlaunched_source_from_row, validate_dispatch, ImageUpdateBatchDispatch,
};
use cma_core_store::sandbox_transactions::image_update_batch_rules::{
    batch_slot, leg_open, leg_terms, record_step, source_deadline, source_unlaunched, LegTerms,
    RecordStep,
};
use cma_core_store::sandbox_transactions::image_update_permit::{
    ImageUpdateEffect, PermitDeadline,
};
use cma_core_store::sandbox_transactions::image_update_permits::ImageUpdateReads;
use cma_core_store::sandbox_transactions::recovery_pause::{ANCHOR_DISPATCH, TARGET_DISPATCH};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_operation_runner::fenced_timeout::{Confirmed, OperationContext};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use layer2_core::ids::AgentCommandId;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::turn_timeout::{TurnTimeout, TurnTimeoutBinding, TurnTimeoutCause};
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox};
use layer2_core::{SandboxId, SubjectId};
use layer3_adapter::wire::v4::{RetainedDirectoryTombstone, RuntimeIdentity};
use layer3_adapter::PromptIdentity;
use mongodb::bson::{self, doc, Bson, Document};
use std::cell::{Cell, RefCell};

const PHASES: [OpExecPhase; 2] = [OpExecPhase::Executing, OpExecPhase::FencingRollback];
const LATER: [&str; 7] = [
    "op_rollback_cause",
    "op_image_update_rollback",
    "op_image_update_anchor_dispatch",
    "op_image_update_suspend_rollback_source",
    "op_image_update_suspend_target",
    "op_image_update_start_anchor",
    "op_image_update_suspend_anchor",
];

/// Every row decodes to the same Sandbox.
pub(super) fn held(sandbox: Sandbox) -> ImageUpdateReads {
    HELD.set(Some(sandbox));
    ImageUpdateReads {
        decode_sandbox: |_| Ok(HELD.with_borrow(|held| held.clone().unwrap())),
        ..READS
    }
}

thread_local! {
    static HELD: RefCell<Option<Sandbox>> = const { RefCell::new(None) };
}

pub(super) fn batch(
    ctx: &OperationContext,
    generation: u64,
    boot: char,
) -> ImageUpdateBatchDispatch {
    let home = sandbox(ctx).lifecycle.home.unwrap();
    ImageUpdateBatchDispatch {
        runtime_id: "runtime".into(),
        receiver: RuntimeIdentity {
            sandbox_id: ctx.sandbox_id.as_str().into(),
            generation,
            home_identity: home.attachment().unwrap().identity().unwrap(),
            boot_id: boot.to_string().repeat(32),
        },
        payload_sha256: "e".repeat(64),
        tombstones: vec![RetainedDirectoryTombstone {
            home_identity: "home".into(),
            incarnation_id: "incarnation".into(),
            path: "/work/removed".into(),
        }],
    }
}

pub(super) fn store<T: serde::Serialize>(row: &mut Document, field: &str, value: &T) {
    row.insert(field, bson::serialize_to_bson(value).unwrap());
}

fn judge(
    ctx: &OperationContext,
    row: &Document,
    generation: u64,
    dispatch: &ImageUpdateBatchDispatch,
) -> Result<(), ApplyError> {
    validate_dispatch(ctx, row, &sandbox(ctx), &target(ctx), generation, dispatch)
}

#[test]
fn each_leg_keeps_its_own_batch() {
    let forward = batch_slot(OpExecPhase::Executing);
    assert_eq!(forward.field, TARGET_DISPATCH);
    assert!(matches!(forward.launch, ImageUpdateEffect::StartTarget));
    assert_eq!(forward.stored_deadline, None);
    let back = batch_slot(OpExecPhase::FencingRollback);
    assert_eq!(back.field, ANCHOR_DISPATCH);
    assert!(matches!(back.launch, ImageUpdateEffect::StartAnchor));
    assert_eq!(
        back.stored_deadline,
        Some("$op_image_update_rollback.deadline_at_ms")
    );
    // The launch permit of each leg has the same phase and the same deadline.
    let route = forward.launch.route();
    assert_eq!(route.phase, OpExecPhase::Executing);
    assert!(matches!(route.deadline, PermitDeadline::Operation));
    let route = back.launch.route();
    assert_eq!(route.phase, OpExecPhase::FencingRollback);
    assert!(matches!(route.deadline, PermitDeadline::Rollback));
}

#[test]
fn a_started_rollback_closes_the_forward_leg() {
    assert!(leg_open(OpExecPhase::Executing, |_| false));
    for later in LATER {
        assert!(!leg_open(OpExecPhase::Executing, |field| field == later));
        assert!(leg_open(OpExecPhase::FencingRollback, |field| field == later));
    }
    for own in ["op_image_update_start_target", TARGET_DISPATCH] {
        assert!(leg_open(OpExecPhase::Executing, |field| field == own));
    }
    use ImageUpdateEffect::*;
    let effects = [
        SuspendRollbackSource,
        SuspendTarget,
        StartAnchor,
        SuspendAnchor,
    ];
    assert_eq!(effects.map(ImageUpdateEffect::field), LATER[3..]);
    assert_eq!(ANCHOR_DISPATCH, LATER[2]);
}

#[test]
fn a_rollback_uses_its_reserved_terms() {
    let operation = LegTerms {
        generation: 7,
        deadline_at_ms: 40,
    };
    let reserved = LegTerms {
        generation: 8,
        deadline_at_ms: 90,
    };
    let reads = Cell::new(0);
    let read = |phase, answer: Result<Option<LegTerms>, u8>| {
        leg_terms(phase, operation, || {
            reads.set(reads.get() + 1);
            answer
        })
    };
    assert_eq!(read(OpExecPhase::Executing, Err(3)), Ok(Some(operation)));
    assert_eq!(reads.get(), 0);
    for answer in [Ok(Some(reserved)), Ok(None), Err(3)] {
        assert_eq!(read(OpExecPhase::FencingRollback, answer), answer);
    }
    assert_eq!(reads.get(), 3);
}

#[test]
fn a_batch_goes_only_to_the_new_boot() {
    let ctx = update(OpExecPhase::Executing);
    let row = row(&ctx);
    assert!(judge(&ctx, &row, 7, &batch(&ctx, 7, 'b')).is_ok());
    let changes: [fn(&mut ImageUpdateBatchDispatch); 11] = [
        |batch| batch.runtime_id = "another".into(),
        |batch| batch.receiver.sandbox_id = "another".into(),
        |batch| batch.receiver.generation = 8,
        |batch| batch.receiver.home_identity = "another".into(),
        |batch| batch.receiver.boot_id = "B".repeat(32),
        |batch| batch.receiver.boot_id = "b".repeat(31),
        |batch| batch.receiver.boot_id = "g".repeat(32),
        |batch| batch.receiver.boot_id = String::new(),
        |batch| batch.payload_sha256 = "E".repeat(64),
        |batch| batch.payload_sha256 = "e".repeat(63),
        |batch| batch.payload_sha256 = "g".repeat(64),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut refused = batch(&ctx, 7, 'b');
        change(&mut refused);
        assert!(conflicts(judge(&ctx, &row, 7, &refused)), "{index}");
    }
    let sent = batch(&ctx, 7, 'b');
    let mut original = target(&ctx);
    original.original.boot_id = Some("b".repeat(32));
    let reused = validate_dispatch(&ctx, &row, &sandbox(&ctx), &original, 7, &sent);
    assert!(conflicts(reused));
    original.original.boot_id = None;
    assert!(validate_dispatch(&ctx, &row, &sandbox(&ctx), &original, 7, &sent).is_ok());
    let mut homeless = sandbox(&ctx);
    homeless.lifecycle.home = None;
    let judged = validate_dispatch(&ctx, &row, &homeless, &target(&ctx), 7, &sent);
    assert!(conflicts(judged));
}

#[test]
fn a_rollback_never_reuses_the_boot_of_the_target() {
    let ctx = update(OpExecPhase::FencingRollback);
    let mut stored = row(&ctx);
    assert!(judge(&ctx, &stored, 8, &batch(&ctx, 8, 'c')).is_ok());
    store(&mut stored, TARGET_DISPATCH, &batch(&ctx, 7, 'b'));
    assert!(judge(&ctx, &stored, 8, &batch(&ctx, 8, 'c')).is_ok());
    assert!(conflicts(judge(&ctx, &stored, 8, &batch(&ctx, 8, 'b'))));
    // The earlier batch must itself belong to the target.
    store(&mut stored, TARGET_DISPATCH, &batch(&ctx, 8, 'b'));
    assert!(conflicts(judge(&ctx, &stored, 8, &batch(&ctx, 8, 'c'))));
    stored.insert(TARGET_DISPATCH, "batch");
    assert!(corrupt(judge(&ctx, &stored, 8, &batch(&ctx, 8, 'c'))).is_some());
    // The forward leg follows no batch, so it does not read one.
    let forward = update(OpExecPhase::Executing);
    assert!(judge(&forward, &stored, 7, &batch(&forward, 7, 'b')).is_ok());
}

#[test]
fn another_batch_never_replaces_the_stored_one() {
    let ctx = update(OpExecPhase::Executing);
    let sent = batch(&ctx, 7, 'b');
    let step = |stored: Option<&ImageUpdateBatchDispatch>| {
        record_step(stored, &sent, |left, right| left == right)
    };
    assert_eq!(step(None), RecordStep::Record);
    assert_eq!(step(Some(&batch(&ctx, 7, 'b'))), RecordStep::Confirm);
    let changes: [fn(&mut ImageUpdateBatchDispatch); 4] = [
        |batch| batch.runtime_id = "another".into(),
        |batch| batch.receiver.boot_id = "c".repeat(32),
        |batch| batch.payload_sha256 = "f".repeat(64),
        |batch| batch.tombstones.clear(),
    ];
    for change in changes {
        let mut other = batch(&ctx, 7, 'b');
        change(&mut other);
        assert_eq!(step(Some(&other)), RecordStep::Supersede);
    }
}

#[test]
fn only_the_forward_leg_must_find_its_source_in_time() {
    assert_eq!(source_deadline(OpExecPhase::Executing, 40), Some(40));
    assert_eq!(source_deadline(OpExecPhase::FencingRollback, 40), None);
}

#[test]
fn an_open_target_launch_hides_the_source() {
    let started = ["op_image_update_start_target", TARGET_DISPATCH];
    let find = |phase, reserved: Option<Option<&u8>>, seen: Option<&str>| {
        source_unlaunched(phase, reserved, |field| Some(field) == seen)
    };
    for reserved in [None, Some(None), Some(Some(&1))] {
        assert!(find(OpExecPhase::FencingRollback, reserved, None));
        for seen in started {
            assert!(find(OpExecPhase::Executing, reserved, Some(seen)));
            let closed = matches!(reserved, Some(Some(_)));
            let found = find(OpExecPhase::FencingRollback, reserved, Some(seen));
            assert_eq!(found, closed);
        }
    }
    assert_eq!(ImageUpdateEffect::StartTarget.field(), started[0]);
}

fn participant(sandbox: &Sandbox) -> Agent {
    let mut agent = agent();
    agent.sandbox_id = sandbox.id.clone();
    agent.owner = sandbox.owner.clone();
    agent.status = AgentStatus::Paused;
    agent.conversation.active_turn = None;
    agent.conversation.turn_timeout = None;
    agent
}

pub(super) fn open_timeout(agent: &Agent) -> TurnTimeout {
    let binding = TurnTimeoutBinding {
        agent_id: agent.id.clone(),
        creation_key: agent.creation_key.clone(),
        creation_fingerprint: agent.creation_fingerprint.clone(),
        command_id: AgentCommandId("command".into()),
        turn_sequence: 1,
        operation_sequence: 1,
        runtime_generation: 4,
        runtime_boot: "b".repeat(32),
        conversation_id: "conversation".into(),
        prompt_id: PromptIdentity::new("conversation", 4, 1).as_str().into(),
    };
    let action = "00000000-0000-4000-8000-000000000001".into();
    TurnTimeout::admit(binding, action, TurnTimeoutCause::ServiceDeadline, 0, 1).unwrap()
}

#[test]
fn only_a_settled_paused_agent_takes_part() {
    let ctx = update(OpExecPhase::Executing);
    let sandbox = sandbox(&ctx);
    assert!(participates(&participant(&sandbox), &sandbox));
    let changes: [fn(&mut Agent); 6] = [
        |agent| agent.sandbox_id = SandboxId("another".into()),
        |agent| agent.owner = SubjectId("another".into()),
        |agent| agent.status = AgentStatus::Ready,
        |agent| agent.status = AgentStatus::Stopped,
        |agent| agent.conversation.active_turn = Some(1),
        |agent| agent.conversation.turn_timeout = Some(open_timeout(agent)),
    ];
    for change in changes {
        let mut refused = participant(&sandbox);
        change(&mut refused);
        assert!(!participates(&refused, &sandbox));
    }
}

#[test]
fn a_malformed_batch_is_corrupt() {
    let ctx = update(OpExecPhase::Executing);
    let mut stored = Document::new();
    assert_eq!(
        read_batch_dispatch(&stored, TARGET_DISPATCH).ok(),
        Some(None)
    );
    let sent = batch(&ctx, 7, 'b');
    store(&mut stored, TARGET_DISPATCH, &sent);
    let read = read_batch_dispatch(&stored, TARGET_DISPATCH);
    assert_eq!(read.ok(), Some(Some(sent)));
    let fields = stored.get_document_mut(TARGET_DISPATCH).unwrap();
    fields.insert("surplus", 1);
    assert!(corrupt(read_batch_dispatch(&stored, TARGET_DISPATCH)).is_some());
    stored.insert(TARGET_DISPATCH, Bson::Null);
    assert!(corrupt(read_batch_dispatch(&stored, TARGET_DISPATCH)).is_some());
}

#[test]
fn a_launched_batch_names_its_leg_and_deadline() {
    let held = doc! {"_id": "sandbox"};
    let mut forward = update(OpExecPhase::Executing);
    forward.lease.deadline_at_ms = 40;
    assert_eq!(
        launched_batch(&forward, held.clone()),
        doc! {"$and": [
            {"_id": "sandbox"},
            {
                "op_image_update_target_dispatch": {"$exists": true},
                "op_image_update_start_target": {"$exists": true},
            },
            {"$expr": {"$lt": [{"$toLong": "$$NOW"}, 40_i64]}},
        ]}
    );
    assert_eq!(
        launched_batch(&update(OpExecPhase::FencingRollback), held),
        doc! {"$and": [
            {"_id": "sandbox"},
            {
                "op_image_update_anchor_dispatch": {"$exists": true},
                "op_image_update_start_anchor": {"$exists": true},
            },
            {"$expr": {"$lt": [
                {"$toLong": "$$NOW"},
                "$op_image_update_rollback.deadline_at_ms",
            ]}},
        ]}
    );
}

#[test]
fn an_unlaunched_source_names_its_leg_and_deadline() {
    let held = doc! {"_id": "sandbox"};
    let mut forward = update(OpExecPhase::Executing);
    forward.lease.deadline_at_ms = 40;
    assert_eq!(
        unlaunched_source(&forward, held.clone()),
        doc! {
            "$and": [
                {"_id": "sandbox"},
                {
                    "op_image_update_start_target": {"$exists": false},
                    "op_image_update_target_dispatch": {"$exists": false},
                },
            ],
            "$expr": {"$lt": [{"$toLong": "$$NOW"}, 40_i64]},
        }
    );
    assert_eq!(
        unlaunched_source(&update(OpExecPhase::FencingRollback), held),
        doc! {"$and": [
            {"_id": "sandbox"},
            {
                "op_image_update_start_anchor": {"$exists": false},
                "op_image_update_anchor_dispatch": {"$exists": false},
            },
        ]}
    );
}

#[test]
fn a_started_rollback_hides_the_forward_batch() {
    let ctx = update(OpExecPhase::Executing);
    let own = sandbox(&ctx);
    let reads = held(own.clone());
    let sent = batch(&ctx, 7, 'b');
    let launch = resume(&ctx, &own, ImageUpdateEffect::StartTarget, 6, ORIGINAL);
    let mut stored = row(&ctx);
    let read = |row: &Document| launched_batch_from_row(reads, &ctx, row);
    assert_eq!(read(&stored).ok(), Some(None));
    store(&mut stored, TARGET_DISPATCH, &sent);
    assert_eq!(read(&stored).ok(), Some(None));
    store(&mut stored, ImageUpdateEffect::StartTarget.field(), &launch);
    assert_eq!(read(&stored).ok(), Some(Some(sent)));
    for later in LATER {
        let mut started = stored.clone();
        started.insert(later, 1);
        // The target is not even decoded.
        started.remove("op_image_update_target");
        assert_eq!(read(&started).ok(), Some(None), "{later}");
    }
    let mut foreign = launch.clone();
    foreign.transition.generation = 5;
    store(
        &mut stored,
        ImageUpdateEffect::StartTarget.field(),
        &foreign,
    );
    assert!(conflicts(read(&stored)));
    store(&mut stored, ImageUpdateEffect::StartTarget.field(), &launch);
    store(&mut stored, TARGET_DISPATCH, &batch(&ctx, 8, 'b'));
    assert!(conflicts(read(&stored)));
}

#[test]
fn a_rollback_returns_the_batch_of_its_own_generation() {
    let ctx = update(OpExecPhase::FencingRollback);
    let own = sandbox(&ctx);
    let reads = held(own.clone());
    let launch = resume(&ctx, &own, ImageUpdateEffect::StartAnchor, 6, ORIGINAL);
    let mut stored = row(&ctx);
    store(&mut stored, ImageUpdateEffect::StartAnchor.field(), &launch);
    store(&mut stored, ANCHOR_DISPATCH, &batch(&ctx, 8, 'c'));
    let read = |row: &Document| launched_batch_from_row(reads, &ctx, row);
    // Without reserved terms there is no generation to compare.
    assert!(conflicts(read(&stored)));
    store(&mut stored, "op_image_update_rollback", &leg(&ctx));
    assert_eq!(read(&stored).ok(), Some(Some(batch(&ctx, 8, 'c'))));
    store(&mut stored, ANCHOR_DISPATCH, &batch(&ctx, 7, 'c'));
    assert!(conflicts(read(&stored)));
}

#[test]
fn a_started_target_hides_the_source_of_a_rollback() {
    let ctx = update(OpExecPhase::FencingRollback);
    let own = sandbox(&ctx);
    let reads = held(own.clone());
    let read = |row: &Document| unlaunched_source_from_row(reads, &ctx, row);
    let mut stored = row(&ctx);
    let source = Some((own.clone(), target(&ctx), None));
    assert_eq!(read(&stored).ok(), Some(source));
    let launch = permit(&ctx, ImageUpdateEffect::StartTarget, 6);
    store(&mut stored, ImageUpdateEffect::StartTarget.field(), &launch);
    assert_eq!(read(&stored).ok(), Some(None));
    let mut closed = leg(&ctx);
    closed.target_finality.closed_launch = Some(launch.transition.clone());
    store(&mut stored, "op_image_update_rollback", &closed);
    let source = Some((own.clone(), target(&ctx), Some(closed)));
    assert_eq!(read(&stored).ok(), Some(source));
    let mut sent = row(&ctx);
    store(&mut sent, TARGET_DISPATCH, &batch(&ctx, 7, 'b'));
    assert_eq!(read(&sent).ok(), Some(None));
    let forward = update(OpExecPhase::Executing);
    let reads = held(sandbox(&forward));
    let mut started = row(&forward);
    started.insert("op_rollback_cause", "cause");
    let found = unlaunched_source_from_row(reads, &forward, &started);
    assert_eq!(found.ok(), Some(None));
}

#[tokio::test]
async fn another_operation_reads_no_batch() {
    let (_, store, mut session) = unreachable_session().await;
    for phase in PHASES {
        let own = update(phase);
        let mut revive = own.clone();
        revive.lease.op_kind = MajorOpKind::ReviveSandbox;
        let sent = batch(&own, 7, 'b');
        assert_eq!(
            store.read_image_update_target(READS, &revive).await,
            Err(SandboxStoreError::Conflict)
        );
        let batch = store.read_image_update_receiver_dispatch(READS, &revive);
        assert_eq!(batch.await, Ok(None));
        let source = store.read_image_update_unlaunched_source(READS, &revive);
        assert_eq!(source.await, Ok(None));
        let lease = store.read_image_update_live_lease(READS.decode_sandbox, &revive);
        assert_eq!(lease.await, Ok(None));
        let participants = store
            .image_update_participants_in(&NoRows, &revive, &mut session)
            .await;
        assert!(matches!(participants, Ok(None)));
        let written = store
            .image_update_batch_in(READS, &mut session, &revive, &sent)
            .await;
        assert_eq!(written.ok(), Some(Confirmed::Superseded));
        let read = store
            .image_update_participants_in(&NoRows, &own, &mut session)
            .await;
        assert!(matches!(read, Err(ApplyError::Driver(_))));
        let read = store
            .image_update_batch_in(READS, &mut session, &own, &sent)
            .await;
        assert!(matches!(read, Err(ApplyError::Driver(_))));
    }
}

#[tokio::test]
async fn an_unanswered_batch_is_unavailable() {
    let store = unreachable_store().await;
    for phase in PHASES {
        let ctx = update(phase);
        assert!(unavailable(
            store.read_image_update_target(READS, &ctx).await
        ));
        let batch_read = store.read_image_update_receiver_dispatch(READS, &ctx);
        assert!(unavailable(batch_read.await));
        let source = store.read_image_update_unlaunched_source(READS, &ctx);
        assert!(unavailable(source.await));
        assert!(unavailable(
            store
                .read_image_update_live_lease(READS.decode_sandbox, &ctx)
                .await
        ));
        let participants = store.read_image_update_participants(&NoRows, &ctx);
        assert!(unavailable(participants.await));
        let sent = batch(&ctx, 7, 'b');
        let written = store.confirm_image_update_batch_dispatch(READS, &ctx, &sent);
        assert!(unavailable(written.await));
    }
}
