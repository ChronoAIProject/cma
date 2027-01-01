use super::cold_receiver::context;
use super::home_dispatch::{receipt, recorded_answer, unbound_home};
use super::retained_decisions::{agent, sandbox};
use super::retained_revive_readback::unreachable_store;
use cma_core_store::create_progress::rules::{
    home_write_plan, late_answer_is_kept, late_answer_result, prepared_child_fence, progress_next,
    publication_time, published_profile, release_route, rollback_window, undispatched_step,
    HomeWritePlan, ProgressNext, ProgressStep, PublishedProfile, UndispatchedStep,
};
use cma_core_store::create_progress::save::{
    dispatched_home, held_progress, without_home, HomeWrite, ObservedRelease,
};
use cma_core_store::create_progress::{
    committed_publication, matches_prepared_workspace, matches_unpublished_prepared_agent,
    open_dispatch, read_prepared_publication_agent, settle_create_work, undispatched_rollback,
};
use cma_core_store::create_rollback::create_allocation_dispatch::{
    cold_allocation_dispatch, cold_allocation_dispatch_forms, journaled_cold_allocation_dispatch,
};
use cma_core_store::create_rollback::home_dispatch::{
    cold_home_dispatch, single_home_dispatch, HOME_ACK, HOME_DISPATCH,
};
use cma_core_store::create_rollback::{startup_operation_id, STARTUP_UNCLAIMED};
use cma_core_store::guarded::TransitionOutcome;
use cma_core_store::work_schema::numbered_phase::operation_phase_filter;
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::profiles::content_digest;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    Agent, AgentStatus, AgentStopReason, ProvisioningExecution, RuntimeBinding, Sandbox,
    SandboxHome, SandboxStatus, SandboxStoreError, SandboxWorkLease,
};
use layer3_adapter::{HomeProvisionReceipt, ReleasedRuntime};
use mongodb::bson::{deserialize_from_document, doc, serialize_to_document, Document};
use std::cell::Cell;
use OpExecPhase::{Executing, FencingRollback};

const AT: &str = "2026-12-31T00:00:00Z";

/// The next aggregate of the Create, one revision after the stored one.
fn next() -> Sandbox {
    let mut next = sandbox();
    next.status = SandboxStatus::Provisioning;
    next.retired_at = None;
    next.credential.delivered = false;
    next.revision = 8;
    next
}

fn encode(next: &Sandbox) -> Result<Document, SandboxStoreError> {
    serialize_to_document(next).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn unavailable<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Unavailable(_)))
}

fn phase(ctx: &OperationContext) -> Document {
    operation_phase_filter("provisioning", ctx, ctx.lease.phase, true).unwrap()
}

#[tokio::test]
async fn an_unanswered_send_counts_from_the_deadline() {
    assert_eq!(rollback_window(FencingRollback), Some("$gte"));
    assert_eq!(rollback_window(Executing), None);
    let ctx = context(FencingRollback);
    let plain = cold_allocation_dispatch(&ctx).unwrap();
    let row = undispatched_rollback(&ctx, plain.clone(), "$gte").unwrap();
    assert_eq!(
        row,
        doc! {"$and": [
            phase(&ctx),
            {"$expr": {"$and": [
                {"$eq": [{"$ifNull": ["$op_lease.admitted_fence", "$op_lease.op_fence"]}, 6_i64]},
                {"$or": [
                    {"$and": [
                        {"$eq": [{"$type": "$op_create_allocation_dispatch"}, "missing"]},
                        {"$in": [{"$type": "$record.lifecycle.home"}, ["missing", "null"]]},
                    ]},
                    {"$and": [
                        {"$eq": ["$op_create_allocation_dispatch", {"$literal": plain}]},
                        {"$or": [
                            {"$eq": [{"$type": "$op_create_home_ack"}, "object"]},
                            {"$gte": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                        ]},
                        {"$eq": [{"$type": "$op_create_provider_posts"}, "missing"]},
                    ]},
                ]},
                {"$eq": [{"$type": "$warm_pool_v2_claim_guard"}, "missing"]},
                {"$eq": [{"$type": "$warm_pool_v2_detached_authority"}, "missing"]},
                {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
            ]}},
        ]}
    );
    // An executing Create is refused before any read.
    let store = unreachable_store().await;
    assert!(matches!(
        store
            .confirm_undispatched_create_rollback(&context(Executing))
            .await,
        Err(SandboxStoreError::Conflict)
    ));
}

#[tokio::test]
async fn an_unanswered_read_confirms_nothing() {
    let store = unreachable_store().await;
    let rollback = context(FencingRollback);
    let confirmed = store.confirm_undispatched_create_rollback(&rollback).await;
    assert!(unavailable(confirmed));
    assert!(unavailable(
        store.create_publication_at(&rollback, AT).await
    ));
    // The fenced write ends with the failed start of its transaction.
    let ctx = context(Executing);
    let calls = Cell::new(0);
    let counted = |next: &Sandbox| {
        calls.set(calls.get() + 1);
        encode(next)
    };
    let release = ReleasedRuntime {
        lane_revisions: None,
        revision: 1,
        agent: "registry.example/agent".into(),
        machine: None,
    };
    let observed = ObservedRelease {
        release: &release,
        store: &(),
        has_lanes: true,
        fence: |_, _, _| panic!("no transaction was opened"),
    };
    let written = store
        .save_cold_create_progress_against_release(&ctx, 7, &next(), counted, observed)
        .await;
    assert!(unavailable(written));
    assert_eq!(calls.get(), 1);
}

#[test]
fn a_marker_needs_an_unbound_home() {
    let unread = || -> Result<bool, SandboxStoreError> { panic!("no marker, no Home") };
    assert_eq!(
        undispatched_step(None, unread),
        Ok(UndispatchedStep::Refuse)
    );
    assert_eq!(
        undispatched_step(Some(false), unread),
        Ok(UndispatchedStep::Confirm)
    );
    for (unbound, step) in [
        (Ok(true), Ok(UndispatchedStep::ReadClaims)),
        (Ok(false), Ok(UndispatchedStep::Refuse)),
        (
            Err(SandboxStoreError::Conflict),
            Err(SandboxStoreError::Conflict),
        ),
    ] {
        assert_eq!(undispatched_step(Some(true), || unbound), step);
    }
}

#[tokio::test]
async fn only_an_executing_create_records_its_dispatch() {
    let store = unreachable_store().await;
    let rollback = context(FencingRollback);
    for refused in [
        store.begin_cold_create_allocation(&rollback).await,
        store
            .begin_journaled_cold_create_allocation(&rollback)
            .await,
    ] {
        assert!(matches!(
            refused,
            Err(SandboxStoreError::InvalidTransaction(
                "create allocation dispatch requires an executing lease"
            ))
        ));
    }
    let ctx = context(Executing);
    assert!(unavailable(store.begin_cold_create_allocation(&ctx).await));
    let journaled = store.begin_journaled_cold_create_allocation(&ctx).await;
    assert!(unavailable(journaled));
}

#[test]
fn a_dispatch_is_recorded_once() {
    let ctx = context(Executing);
    let marker = journaled_cold_allocation_dispatch(&ctx).unwrap();
    assert_eq!(
        open_dispatch(&ctx, &marker, "$lt").unwrap(),
        doc! {"$and": [
            phase(&ctx),
            {"$expr": {"$and": [
                {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                {"$or": [
                    {"$eq": [{"$type": "$op_create_allocation_dispatch"}, "missing"]},
                    {"$eq": ["$op_create_allocation_dispatch", {"$literal": marker}]},
                ]},
            ]}},
        ]}
    );
}

#[test]
fn a_retry_keeps_the_committed_time() {
    type Stored<'a> = Option<Result<&'a str, u8>>;
    let missing: Stored<'_> = None;
    assert_eq!(publication_time(missing, "new"), Ok("new"));
    assert_eq!(publication_time(Some(Ok::<_, u8>("old")), "new"), Ok("old"));
    assert_eq!(publication_time(Some(Err(1_u8)), "new"), Err(1));
    // Only the row that this fence itself ended counts as committed.
    let ctx = context(Executing);
    assert_eq!(
        committed_publication(&ctx).unwrap(),
        doc! {
            "_id": ctx.sandbox_id.as_str(),
            "op_lease.op_id": "create",
            "op_lease.op_fence": 8_i64,
            "op_terminal_result.op_fence": 8_i64,
        }
    );
}

#[test]
fn a_settled_create_keeps_its_proof() {
    let mut parent = next();
    let work = &mut parent.work;
    work.execution = Some(ProvisioningExecution::default());
    work.prepared_installation_digest = Some("d".repeat(64));
    work.next_fence = 9;
    work.attempts = 3;
    work.lease = Some(SandboxWorkLease {
        holder: "member".into(),
        fence: 8,
        expires_at: AT.into(),
    });
    let before = parent.work.clone();
    settle_create_work(&mut parent, AT);
    let settled = &parent.work;
    assert_eq!(settled.execution, before.execution);
    assert_eq!(settled.authority_protocol, before.authority_protocol);
    assert_eq!(
        settled.prepared_installation_digest,
        before.prepared_installation_digest
    );
    assert_eq!((settled.next_fence, settled.attempts), (9, 0));
    assert_eq!(settled.ready_at, AT);
    assert!(settled.lease.is_none() && settled.retirement_credential_recovery.is_none());
}

#[test]
fn a_prepared_child_starts_before_its_create() {
    for (origin, child) in [
        (0, 2),
        (1, 1),
        (2, 2),
        (3, 2),
        (4, 3),
        (u64::MAX, u64::MAX - 1),
    ] {
        assert_eq!(prepared_child_fence(origin), child);
    }
}

pub(super) fn workspace_lease(ctx: &OperationContext, fence: u64) -> ActiveOpLease {
    let operation = ctx.keys().supervisor_operation_key("prepared-workspace");
    let mut lease = ActiveOpLease::successor(
        None,
        operation.to_string(),
        MajorOpKind::CreateWorkspace,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    lease.op_fence = fence;
    lease
}

#[test]
fn a_prepared_workspace_is_untouched() {
    // The Create was admitted under fence 6, so its Workspace starts at 5.
    let ctx = context(Executing);
    assert!(matches_prepared_workspace(&ctx, &workspace_lease(&ctx, 5)));
    assert!(!matches_prepared_workspace(&ctx, &workspace_lease(&ctx, 6)));
    let mut other = workspace_lease(&ctx, 5);
    other.op_kind = MajorOpKind::ReviveSandbox;
    assert!(!matches_prepared_workspace(&ctx, &other));
}

#[test]
fn prepared_workspace_rejects_a_foreign_operation_at_the_same_fence() {
    let mut ctx = context(Executing);
    ctx.lease = ActiveOpLease::successor(
        None,
        "fixture-create".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    let expected = ctx.keys().supervisor_operation_key("prepared-workspace");
    let mut lease = ActiveOpLease::successor(
        None,
        expected.to_string(),
        MajorOpKind::CreateWorkspace,
        "fixture-member".into(),
        0,
    )
    .unwrap();
    assert!(matches_prepared_workspace(&ctx, &lease));
    lease.op_id = "foreign-workspace-operation".into();
    assert!(!matches_prepared_workspace(&ctx, &lease));
    lease.op_id = expected.to_string();
    lease.phase = OpExecPhase::FencingRollback;
    assert!(!matches_prepared_workspace(&ctx, &lease));
    lease.phase = OpExecPhase::Executing;
    let taken_over = lease.take_over("fixture-successor".into(), 6_000).unwrap();
    assert!(!matches_prepared_workspace(&ctx, &taken_over));
}

/// An Agent before its first start, and the lease of its admission.
fn starting() -> (Agent, ActiveOpLease) {
    let mut agent = agent();
    agent.status = AgentStatus::Starting;
    agent.conversation.runtime_generation = None;
    let operation = startup_operation_id(&agent.origin, &agent.owner, &agent.creation_key);
    let lease = deserialize_from_document(doc! {
        "op_id": operation, "op_kind": "start_agent", "op_fence": 1_i64,
        "owner_member": STARTUP_UNCLAIMED, "lease_until_ms": 0_i64,
        "deadline_at_ms": 200_i64, "phase": "executing",
    })
    .unwrap();
    (agent, lease)
}

#[test]
fn a_prepared_agent_is_untouched() {
    let (agent, mut lease) = starting();
    assert!(matches_unpublished_prepared_agent(&agent, &lease));
    type Change = fn(&mut Agent);
    let changes: [Change; 4] = [
        |agent| agent.status = AgentStatus::Ready,
        |agent| agent.requested_stop_reason = Some(AgentStopReason::Owner),
        |agent| agent.conversation.conversation_id = Some("conversation".into()),
        |agent| agent.conversation.runtime_generation = Some(1),
    ];
    for change in changes {
        let mut changed = agent.clone();
        change(&mut changed);
        assert!(!matches_unpublished_prepared_agent(&changed, &lease));
    }
    lease.op_id = "another".into();
    assert!(!matches_unpublished_prepared_agent(&agent, &lease));
}

#[test]
fn only_the_same_profile_is_read() {
    type Digest = Result<String, u8>;
    let unread = || -> Digest { panic!("the same profile needs no digest") };
    let same = |stored: u8, expected: u8| stored == expected;
    assert_eq!(
        published_profile(1, 1, same, "d", unread),
        Ok(PublishedProfile::Same)
    );
    for (digest, profile) in [
        (Ok("d".to_owned()), Ok(PublishedProfile::Changed)),
        (Ok("e".to_owned()), Ok(PublishedProfile::Corrupt)),
        (Err(3_u8), Err(3)),
    ] {
        assert_eq!(published_profile(1, 2, same, "d", || digest), profile);
    }
}

#[test]
fn a_published_agent_keeps_its_profile() {
    let mut stored = agent();
    stored.profile.digest = content_digest(&stored.profile.content).unwrap();
    let row = |agent: &Agent| doc! {"record": serialize_to_document(agent).unwrap()};
    let read = |row: &Document| {
        deserialize_from_document::<Agent>(row.get_document("record").unwrap().clone())
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    };
    let unread = |_: &Document| -> Result<Agent, SandboxStoreError> { panic!("another profile") };
    let published = read_prepared_publication_agent(&row(&stored), &stored.profile, read);
    assert_eq!(published.unwrap().id, stored.id);
    let mut expected = stored.profile.clone();
    expected.revision += 1;
    assert!(matches!(
        read_prepared_publication_agent(&row(&stored), &expected, unread),
        Err(SandboxStoreError::Conflict)
    ));
    stored.profile.digest = "e".repeat(64);
    let corrupt = read_prepared_publication_agent(&row(&stored), &expected, unread);
    assert!(
        matches!(corrupt, Err(SandboxStoreError::Corrupt(message)) if message == "Agent profile digest disagrees with its content")
    );
    let missing = read_prepared_publication_agent(&doc! {"record": {}}, &expected, unread);
    assert!(matches!(missing, Err(SandboxStoreError::Corrupt(_))));
}

/// The bound Home of this Create and the provider's answer to its request.
fn answered() -> (SandboxHome, HomeProvisionReceipt) {
    let mut home = unbound_home();
    let answer = recorded_answer(&home.request, "create");
    home.receipt = Some(receipt(&home.request));
    (home, deserialize_from_document(answer).unwrap())
}

#[tokio::test]
async fn an_answer_names_the_stored_home() {
    let store = unreachable_store().await;
    let ctx = context(Executing);
    let (home, answer) = answered();
    let mut bound = next();
    bound.lifecycle.home = Some(Box::new(home.clone()));
    // The exact answer and a Home without one reach the store.
    let written = store
        .save_dispatched_home(&ctx, 7, &bound, Some(&answer), encode)
        .await;
    assert!(unavailable(written));
    let written = store
        .save_dispatched_home(&ctx, 7, &bound, None, encode)
        .await;
    assert!(unavailable(written));
    // Every other answer is refused before the store is asked.
    let unencoded = |_: &Sandbox| -> Result<Document, SandboxStoreError> { panic!("refused") };
    let foreign: HomeProvisionReceipt =
        deserialize_from_document(recorded_answer(&home.request, "another")).unwrap();
    let mut other_volume = bound.clone();
    let stored = other_volume.lifecycle.home.as_deref_mut().unwrap();
    stored.receipt.as_mut().unwrap().storage_generation = "another-uid".into();
    let mut unbound = bound.clone();
    unbound.lifecycle.home.as_deref_mut().unwrap().receipt = None;
    for (next, answer) in [
        (&bound, &foreign),
        (&other_volume, &answer),
        (&unbound, &answer),
    ] {
        let refused = store
            .save_dispatched_home(&ctx, 7, next, Some(answer), unencoded)
            .await;
        assert!(matches!(refused, Err(SandboxStoreError::Conflict)));
    }
}

#[test]
fn a_home_write_names_its_marker_and_answer() {
    let ctx = context(Executing);
    let (home, answer) = answered();
    let bound = home.attachment().unwrap();
    let plain = cold_home_dispatch(&ctx, &home.request).unwrap();
    let single = single_home_dispatch(plain.clone());
    // Without an answer both markers are accepted, but no recorded answer.
    let unanswered = HomeWrite {
        guard: doc! {
            HOME_DISPATCH: {"$in": [&plain, &single]},
            HOME_ACK: {"$exists": false},
        },
        answer: None,
    };
    assert_eq!(dispatched_home(&ctx, &bound, None), Ok(unanswered));
    // The own answer needs the marker of a single request, and it may be recorded already.
    let recorded = serialize_to_document(&answer).unwrap();
    let own = HomeWrite {
        guard: doc! {
            HOME_DISPATCH: &single,
            "$or": [{HOME_ACK: {"$exists": false}}, {HOME_ACK: &recorded}],
        },
        answer: Some(recorded),
    };
    assert_eq!(dispatched_home(&ctx, &bound, Some(&answer)), Ok(own));
    let foreign = recorded_answer(&home.request, "another");
    let foreign: HomeProvisionReceipt = deserialize_from_document(foreign).unwrap();
    let refused = dispatched_home(&ctx, &bound, Some(&foreign));
    assert_eq!(refused, Err(SandboxStoreError::Conflict));
    // The rule itself keeps the answer and judges only one that exists.
    let unread = |_: u8| -> bool { panic!("no answer was given") };
    assert_eq!(home_write_plan(None, unread), HomeWritePlan::EitherMarker);
    let judged = |answer| home_write_plan(Some(answer), |answer: u8| answer == 7);
    assert_eq!(judged(7), HomeWritePlan::SingleMarker(7));
    assert_eq!(judged(8), HomeWritePlan::Refuse);
}

#[test]
fn an_unwritten_answer_is_kept() {
    use TransitionOutcome::{Applied, StaleFence, Superseded};
    assert!(!late_answer_is_kept(Some(Applied)));
    for written in [Some(StaleFence), Some(Superseded), None] {
        assert!(late_answer_is_kept(written));
    }
    for written in [Ok(StaleFence), Ok(Superseded), Err(1_u8)] {
        assert_eq!(late_answer_result(written, Superseded), Ok(Superseded));
        assert_eq!(late_answer_result(written, Applied), written);
        assert_eq!(late_answer_result(written, StaleFence), written);
    }
}

#[tokio::test]
async fn progress_is_the_next_revision() {
    let store = unreachable_store().await;
    let ctx = context(Executing);
    let bound = |generation: Option<u64>, boot: &str| {
        let mut next = next();
        next.runtime = Some(RuntimeBinding {
            runtime_id: "agent-sandbox:member:uid".into(),
            runtime_version: "image".into(),
            provision_generation: generation,
            boot_id: Some(boot.into()),
            bound_at: AT.into(),
        });
        // A runtime with a recorded boot needs its bound Home.
        next.lifecycle.home = Some(Box::new(answered().0));
        next.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
        next
    };
    let own = bound(Some(ctx.runtime_generation), &"a".repeat(32));
    for next in [&next(), &own] {
        let written = store.save_cold_create_progress(&ctx, 7, next, encode).await;
        assert!(unavailable(written));
    }
    let unencoded = |_: &Sandbox| -> Result<Document, SandboxStoreError> { panic!("refused") };
    // A row that contradicts itself is never encoded.
    let mut damaged = next();
    damaged.credential.delivered = true;
    let written = store.save_cold_create_progress(&ctx, 7, &damaged, unencoded);
    assert!(matches!(written.await, Err(SandboxStoreError::Corrupt(_))));
    let mut other = next();
    other.id = layer2_core::SandboxId("sbx_other".into());
    let mut active = next();
    active.status = SandboxStatus::Active;
    let rollback = context(FencingRollback);
    for (ctx, revision, next) in [
        (&rollback, 7, &next()),
        (&ctx, 6, &next()),
        (&ctx, 8, &next()),
        (&ctx, u64::MAX, &next()),
        (&ctx, 7, &other),
        (&ctx, 7, &active),
        (&ctx, 7, &bound(Some(1), &"a".repeat(32))),
        (&ctx, 7, &bound(None, &"a".repeat(32))),
        (&ctx, 7, &bound(Some(ctx.runtime_generation), "A")),
    ] {
        let refused = store
            .save_cold_create_progress(ctx, revision, next, unencoded)
            .await;
        assert!(matches!(
            refused,
            Err(SandboxStoreError::InvalidTransaction(
                "invalid cold create progress"
            ))
        ));
    }
}

#[test]
fn a_write_names_the_held_row() {
    let ctx = context(Executing);
    let forms = cold_allocation_dispatch_forms(&ctx).unwrap();
    let next = next();
    assert_eq!(
        held_progress(&ctx, &forms, &next, 7, "$lt").unwrap(),
        doc! {"$and": [
            phase(&ctx),
            {"$expr": {"$and": [
                {"$eq": ["$revision", 7_i64]},
                {"$eq": ["$owner", {"$literal": next.owner.as_str()}]},
                {"$in": ["$op_create_allocation_dispatch", {"$literal": forms.to_vec()}]},
                {"$lt": [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]},
                {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
            ]}},
        ]}
    );
    assert_eq!(
        without_home(),
        doc! {"$expr": {"$in": [{"$type": "$record.lifecycle.home"}, ["missing", "null"]]}}
    );
    assert!(matches!(
        held_progress(&ctx, &forms, &next, u64::MAX, "$lt"),
        Err(SandboxStoreError::Corrupt(_))
    ));
}

#[test]
fn a_release_is_fenced_with_its_home() {
    for (release, has_lanes, initial_home, fenced) in [
        (None, true, false, None),
        (None, false, false, None),
        (Some(4), true, true, Some(4)),
        (Some(4), false, true, None),
    ] {
        let route = release_route(release, has_lanes);
        assert_eq!((route.initial_home, route.fenced), (initial_home, fenced));
    }
}

#[test]
fn only_an_attempt_without_effect_is_repeated() {
    use TransitionOutcome::{Applied, StaleFence, Superseded};
    let failed = |transient| ProgressStep::Failed { transient };
    for (step, first, last) in [
        (
            failed(true),
            ProgressNext::TryAgain,
            ProgressNext::ReturnFailure,
        ),
        (
            failed(false),
            ProgressNext::ReturnFailure,
            ProgressNext::ReturnFailure,
        ),
        (
            ProgressStep::Written(Applied),
            ProgressNext::Commit,
            ProgressNext::Commit,
        ),
        (
            ProgressStep::Written(StaleFence),
            ProgressNext::ReturnRefusal,
            ProgressNext::ReturnRefusal,
        ),
        (
            ProgressStep::Written(Superseded),
            ProgressNext::ReturnRefusal,
            ProgressNext::ReturnRefusal,
        ),
        (
            ProgressStep::Refused,
            ProgressNext::ReturnRefusal,
            ProgressNext::ReturnRefusal,
        ),
        (
            ProgressStep::Committed,
            ProgressNext::Applied,
            ProgressNext::Applied,
        ),
        (
            ProgressStep::CommitAborted,
            ProgressNext::TryAgain,
            ProgressNext::Unresolved,
        ),
        (
            ProgressStep::CommitUncertain,
            ProgressNext::Unresolved,
            ProgressNext::Unresolved,
        ),
    ] {
        assert_eq!(progress_next(step, 0, 5), first);
        assert_eq!(progress_next(step, 4, 5), last);
    }
}
