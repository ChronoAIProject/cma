use super::cold_receiver::context;
use super::retained_revive_readback::unreachable_store;
use cma_core_store::create_progress::cold_allocation::{
    absent_claim_uid, claim_cleanup, current_claim_guard, fence_v2_claim_guard_rollback,
    guarded_rollback, journaled_create, older_claim_guard, recorded_dispatch, stored_owner,
    unbound_create, unsent_journaled_create, v2_claim_debt_key, OlderClaimCleanup,
    V2ClaimGuardRollback,
};
use cma_core_store::create_progress::cold_allocation_rules::{
    allocation_is_read, claim_guard_is_read, claim_is_absent, first_send_is_open, own_dispatch,
    send_is_recorded, unbound_route, ClaimFinality, ColdAllocation, GuardSettlement, UnboundRoute,
};
use cma_core_store::create_rollback::create_allocation_dispatch::rules::ColdDispatchRefusal;
use cma_core_store::create_rollback::create_allocation_dispatch::{
    cold_allocation_dispatch_forms, journaled_cold_allocation_dispatch,
};
use cma_core_store::create_rollback::V2ClaimGuardRecord;
use cma_core_store::work_schema::numbered_phase::operation_phase_filter;
use cma_operation_runner::fenced_timeout::OperationContext;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::SandboxStoreError;
use layer2_core::{CompensationDebtKind, DeterministicKeyTree};
use mongodb::bson::{doc, serialize_to_document, Document};
use std::cell::Cell;
use OpExecPhase::{Executing, FencingRollback};

const DISPATCH: &str = "op_create_allocation_dispatch";

fn unavailable<T>(result: Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Unavailable(_)))
}

fn corrupt<T>(result: Result<T, SandboxStoreError>, text: &str) -> bool {
    matches!(result, Err(SandboxStoreError::Corrupt(message)) if message == text)
}

fn phase(ctx: &OperationContext) -> Document {
    operation_phase_filter("provisioning", ctx, ctx.lease.phase, true).unwrap()
}

/// The claim guard that this Create itself recorded.
fn guard(ctx: &OperationContext) -> V2ClaimGuardRecord {
    V2ClaimGuardRecord {
        debt_key: "debt".into(),
        claim_key: ctx.keys().pool_claim_lease_key().as_str().into(),
        claim_name: "claim".into(),
        pool_id: "pool".into(),
        op_id: ctx.lease.op_id.clone(),
        origin_fence: ctx.lease.originating_fence(),
        runtime_generation: ctx.runtime_generation,
    }
}

fn unread(_: &Document) -> Option<OlderClaimCleanup> {
    panic!("no older debt was read")
}

#[test]
fn a_rollback_is_confirmed_on_its_own_path() {
    let unread = || -> bool { panic!("an executing Create needs no dispatch") };
    for epoch in [0, 9] {
        let route = unbound_route(Executing, epoch, unread);
        assert_eq!(route, UnboundRoute::Executing);
    }
    for (epoch, valid, route) in [
        (9, true, UnboundRoute::Rollback),
        (9, false, UnboundRoute::Refuse),
        (0, true, UnboundRoute::Refuse),
    ] {
        assert_eq!(unbound_route(FencingRollback, epoch, || valid), route);
    }
}

#[tokio::test]
async fn a_foreign_create_is_refused_before_any_read() {
    let store = unreachable_store().await;
    // Another operation and an unclaimed Sandbox read nothing.
    let mut prepared = context(Executing);
    prepared.lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
    let mut unclaimed = context(Executing);
    unclaimed.owner_epoch = 0;
    for ctx in [&prepared, &unclaimed] {
        assert!(!store.confirm_unbound_cold_create(ctx).await.unwrap());
        assert!(!store.confirm_recorded_cold_allocation(ctx).await.unwrap());
    }
    let mut foreign = context(FencingRollback);
    foreign.lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
    assert!(!store.confirm_unbound_cold_create(&foreign).await.unwrap());
    for ctx in [&foreign, &context(Executing)] {
        let read = store.read_v2_claim_guard_for_rollback(ctx, unread).await;
        assert_eq!(read, Ok(None));
    }
    let mut other_target = context(FencingRollback);
    other_target.sandbox_id = layer2_core::SandboxId("sbx_other".into());
    let read = store.read_v2_claim_guard_for_rollback(&other_target, unread);
    assert_eq!(read.await, Ok(None));
    // The own Create asks the store on each path.
    assert!(unavailable(
        store.confirm_unbound_cold_create(&context(Executing)).await
    ));
    assert!(unavailable(
        store
            .confirm_unbound_cold_create(&context(FencingRollback))
            .await
    ));
    let own = context(Executing);
    let recorded = store.confirm_recorded_cold_allocation(&own);
    assert!(unavailable(recorded.await));
}

#[tokio::test]
async fn a_damaged_create_is_no_foreign_one() {
    let store = unreachable_store().await;
    let far_origin = |phase| {
        let mut ctx = context(phase);
        // Only the stored form names the admitted fence.
        let mut lease = serde_json::to_value(&ctx.lease).unwrap();
        lease["op_fence"] = u64::MAX.into();
        lease["admitted_fence"] = u64::MAX.into();
        ctx.lease = serde_json::from_value(lease).unwrap();
        assert_eq!(ctx.lease.originating_fence(), u64::MAX);
        ctx
    };
    let far_generation = |phase| {
        let mut ctx = context(phase);
        ctx.runtime_generation = u64::MAX;
        ctx
    };
    // The origin is judged before the generation.
    let both = |phase| {
        let mut ctx = far_origin(phase);
        ctx.runtime_generation = u64::MAX;
        ctx
    };
    const ORIGIN: &str = "origin_fence exceeds the BSON integer range";
    const GENERATION: &str = "runtime_generation exceeds the BSON integer range";
    let damaged: [(&dyn Fn(OpExecPhase) -> OperationContext, &str); 3] = [
        (&far_origin, ORIGIN),
        (&far_generation, GENERATION),
        (&both, ORIGIN),
    ];
    for (ctx, text) in damaged {
        // Both reads stop before the unreachable store is asked.
        let recorded = store
            .confirm_recorded_cold_allocation(&ctx(Executing))
            .await;
        assert!(corrupt(recorded, text));
        let rollback = ctx(FencingRollback);
        let guard = store.read_v2_claim_guard_for_rollback(&rollback, unread);
        assert!(corrupt(guard.await, text));
        // Another operation is no cold Create, however large its numbers are.
        let mut foreign = rollback;
        foreign.lease.op_kind = MajorOpKind::ClaimPreparedSandbox;
        let guard = store.read_v2_claim_guard_for_rollback(&foreign, unread);
        assert_eq!(guard.await, Ok(None));
    }
    assert!(matches!(own_dispatch(Ok(7)), Ok(Some(7))));
    let refused = |refusal| own_dispatch(Err::<u8, _>(refusal));
    assert!(matches!(refused(ColdDispatchRefusal::Invalid), Ok(None)));
    assert!(matches!(
        refused(ColdDispatchRefusal::OriginFence),
        Err(ColdDispatchRefusal::OriginFence)
    ));
    assert!(matches!(
        refused(ColdDispatchRefusal::RuntimeGeneration),
        Err(ColdDispatchRefusal::RuntimeGeneration)
    ));
}

#[tokio::test]
async fn an_unanswered_read_proves_nothing() {
    let store = unreachable_store().await;
    let ctx = context(FencingRollback);
    assert!(unavailable(store.has_journaled_cold_allocation(&ctx).await));
    assert!(unavailable(
        store.confirm_unsent_journaled_create(&ctx).await
    ));
    assert!(unavailable(store.pool_claim_is_absent(&ctx, "owner").await));
    let read = store.read_v2_claim_guard_for_rollback(&ctx, unread).await;
    assert!(unavailable(read));
    // An executing Create never asks whether its claim was sent.
    let executing = context(Executing);
    let unsent = store.confirm_unsent_journaled_create(&executing);
    assert_eq!(unsent.await, Ok(false));
}

#[test]
fn only_a_claimed_create_reads_its_marker() {
    assert!(allocation_is_read(1, Executing));
    assert!(!allocation_is_read(0, Executing));
    assert!(!allocation_is_read(1, FencingRollback));
}

#[test]
fn both_historical_forms_are_recorded() {
    let forms = cold_allocation_dispatch_forms(&context(Executing)).unwrap();
    let [plain, journaled] = &forms;
    let read = |row: Document| recorded_dispatch(&row, &forms);
    assert_eq!(read(doc! {}), Ok(ColdAllocation::Undispatched));
    for marker in [plain, journaled] {
        assert_eq!(read(doc! {DISPATCH: marker}), Ok(ColdAllocation::Recorded));
    }
    let mut changed = plain.clone();
    changed.insert("runtime_generation", 1_i64);
    let text = "create allocation dispatch identity changed";
    assert!(corrupt(read(doc! {DISPATCH: changed}), text));
    assert!(corrupt(read(doc! {DISPATCH: "marker"}), text));
    assert!(corrupt(read(doc! {DISPATCH: null}), text));
}

#[test]
fn a_row_is_either_open_or_sent() {
    use ColdAllocation::{Recorded, Undispatched};
    for (observed, open, sent) in [
        (Some(Undispatched), true, false),
        (Some(Recorded), false, true),
        (None, false, false),
    ] {
        assert_eq!(first_send_is_open(observed), open);
        assert_eq!(send_is_recorded(observed), sent);
    }
}

#[test]
fn a_claim_leaves_a_lease_or_a_debt() {
    for (lease, debt, absent) in [
        (false, Some(false), true),
        (false, Some(true), false),
        (false, None, false),
        (true, None, false),
        (true, Some(false), false),
    ] {
        assert_eq!(claim_is_absent(lease, debt), absent);
    }
}

#[test]
fn only_a_create_in_rollback_reads_its_guard() {
    let provision = MajorOpKind::ProvisionSandbox;
    assert!(claim_guard_is_read(provision, FencingRollback));
    assert!(!claim_guard_is_read(provision, Executing));
    let prepared = MajorOpKind::ClaimPreparedSandbox;
    assert!(!claim_guard_is_read(prepared, FencingRollback));
}

fn rollback(ctx: &OperationContext, post: Option<Document>) -> V2ClaimGuardRollback {
    let journaled = journaled_cold_allocation_dispatch(ctx).unwrap();
    V2ClaimGuardRollback {
        guard: guard(ctx),
        pre_upgrade: false,
        marker: Some(journaled.clone()),
        journaled,
        post,
    }
}

#[test]
fn a_missing_answer_proves_nothing_alone() {
    use ClaimFinality::{Ambiguous, Observed, Refused, Unsent};
    let ctx = context(FencingRollback);
    let [plain, _] = cold_allocation_dispatch_forms(&ctx).unwrap();
    let journaled = rollback(&ctx, None);
    assert_eq!(journaled.post_finality(), Unsent);
    type Change = Box<dyn Fn(&mut V2ClaimGuardRollback)>;
    let changes: [Change; 3] = [
        Box::new(|read| read.pre_upgrade = true),
        Box::new(|read| read.marker = None),
        Box::new(move |read| read.marker = Some(plain.clone())),
    ];
    for change in changes {
        let mut changed = journaled.clone();
        change(&mut changed);
        assert_eq!(changed.post_finality(), Ambiguous);
    }
    for (post, finality) in [
        (doc! {"refused": true, "object": {"uid": "uid"}}, Refused),
        (doc! {"refused": true}, Refused),
        (
            doc! {"refused": false, "object": {"uid": "uid"}},
            Observed { claim_uid: "uid" },
        ),
        (
            doc! {"object": {"uid": "uid"}},
            Observed { claim_uid: "uid" },
        ),
        (doc! {"object": {"uid": ""}}, Ambiguous),
        (doc! {"object": {}}, Ambiguous),
        (doc! {"refused": "true"}, Ambiguous),
        (doc! {}, Ambiguous),
    ] {
        assert_eq!(rollback(&ctx, Some(post)).post_finality(), finality);
    }
}

#[test]
fn a_current_guard_names_this_create() {
    let ctx = context(FencingRollback);
    let own = guard(&ctx);
    let row = |guard: &V2ClaimGuardRecord| doc! {"warm_pool_v2_claim_guard": serialize_to_document(guard).unwrap()};
    assert_eq!(current_claim_guard(&doc! {}, &ctx), Ok(None));
    assert_eq!(current_claim_guard(&row(&own), &ctx), Ok(Some(own.clone())));
    type Change = fn(&mut V2ClaimGuardRecord);
    let changes: [Change; 4] = [
        |guard| guard.op_id = "another".into(),
        |guard| guard.origin_fence += 1,
        |guard| guard.runtime_generation += 1,
        |guard| guard.claim_key = "another".into(),
    ];
    for change in changes {
        let mut changed = own.clone();
        change(&mut changed);
        let text = "v2 claim guard disagrees with Create operation";
        assert!(corrupt(current_claim_guard(&row(&changed), &ctx), text));
    }
    let damaged = doc! {"warm_pool_v2_claim_guard": {"debt_key": "debt"}};
    let text = "invalid v2 claim guard record";
    assert!(corrupt(current_claim_guard(&damaged, &ctx), text));
}

#[test]
fn an_older_debt_names_this_create() {
    let ctx = context(FencingRollback);
    let own = OlderClaimCleanup {
        claim_key: ctx.keys().pool_claim_lease_key().as_str().into(),
        claim_name: "claim".into(),
        pool_id: "pool".into(),
        sandbox_id: ctx.sandbox_id.as_str().into(),
        is_prepared_refill: false,
    };
    let row = doc! {"payload": {"stored": 1_i32}};
    let read = |cleanup: Option<OlderClaimCleanup>| {
        older_claim_guard(&row, &ctx, "debt".into(), |payload| {
            assert_eq!(payload, &doc! {"stored": 1_i32});
            cleanup
        })
    };
    assert_eq!(read(Some(own.clone())), Ok(guard(&ctx)));
    type Change = fn(&mut OlderClaimCleanup);
    let changes: [Change; 3] = [
        |cleanup| cleanup.claim_key = "another".into(),
        |cleanup| cleanup.sandbox_id = "sbx_other".into(),
        |cleanup| cleanup.is_prepared_refill = true,
    ];
    for change in changes {
        let mut changed = own.clone();
        change(&mut changed);
        let text = "pre-upgrade pool claim guard disagrees with Create operation";
        assert!(corrupt(read(Some(changed)), text));
    }
    let text = "invalid pre-upgrade pool claim guard payload";
    assert!(corrupt(read(None), text));
    let missing = older_claim_guard(&doc! {}, &ctx, "debt".into(), unread);
    let text = "pre-upgrade pool claim guard payload missing";
    assert!(corrupt(missing, text));
}

#[tokio::test]
async fn a_debt_names_its_origin() {
    let ctx = context(FencingRollback);
    // A takeover keeps the key, because it holds the first fence.
    let key = DeterministicKeyTree::new(ctx.sandbox_id.as_str(), "create", 6)
        .compensation_debt_key(CompensationDebtKind::PoolClaimCleanup);
    assert_eq!(v2_claim_debt_key(&ctx, "owner"), Ok(key.clone()));
    assert_eq!(
        claim_cleanup(&ctx, "claim-key", &key),
        doc! {"$or": [
            {"_id": key},
            {
                "sandbox_id": ctx.sandbox_id.as_str(),
                "kind": CompensationDebtKind::PoolClaimCleanup.as_str(),
                "payload.claim_key": "claim-key",
            },
        ]}
    );
    let text = "invalid v2 claim debt origin";
    let mut unnamed = ctx.clone();
    unnamed.lease.op_id = String::new();
    assert!(corrupt(v2_claim_debt_key(&ctx, ""), text));
    assert!(corrupt(v2_claim_debt_key(&unnamed, "owner"), text));
    // A missing owner ends the read before the store is asked.
    let store = unreachable_store().await;
    assert!(corrupt(store.pool_claim_is_absent(&ctx, "").await, text));
}

#[test]
fn a_row_without_an_owner_is_corrupt() {
    assert_eq!(stored_owner(&doc! {"owner": "owner"}), Ok("owner"));
    for row in [doc! {}, doc! {"owner": 1_i32}] {
        assert!(corrupt(stored_owner(&row), "sandbox owner missing"));
    }
}

#[test]
fn each_read_names_the_held_row() {
    let rollback = context(FencingRollback);
    let forms = cold_allocation_dispatch_forms(&rollback).unwrap();
    for ctx in [&rollback, &context(Executing)] {
        assert_eq!(
            journaled_create(ctx).unwrap(),
            doc! {"$and": [
                phase(ctx),
                {"$expr": {"$eq": ["$op_create_allocation_dispatch", {"$literal": &forms[1]}]}},
            ]}
        );
    }
    assert_eq!(
        guarded_rollback(&rollback, &forms).unwrap(),
        doc! {"$and": [
            phase(&rollback),
            {"warm_pool_v2_detached_authority": {"$exists": false}},
            {"$expr": {"$in": ["$op_create_allocation_dispatch", {"$literal": forms.to_vec()}]}},
        ]}
    );
    let ctx = context(Executing);
    assert_eq!(
        unbound_create(&ctx).unwrap(),
        doc! {"$and": [
            phase(&ctx),
            {"$expr": {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]}},
        ]}
    );
}

#[test]
fn an_unsent_create_recorded_nothing() {
    let ctx = context(FencingRollback);
    let marker = journaled_cold_allocation_dispatch(&ctx).unwrap();
    assert_eq!(
        unsent_journaled_create(&ctx).unwrap(),
        doc! {"$and": [
            phase(&ctx),
            {"$expr": {"$and": [
                {"$eq": ["$op_create_allocation_dispatch", {"$literal": marker}]},
                {"$eq": [{"$type": "$op_create_provider_posts"}, "missing"]},
                {"$eq": [{"$type": "$warm_pool_v2_claim_guard"}, "missing"]},
                {"$eq": [{"$type": "$warm_pool_v2_detached_authority"}, "missing"]},
                {"$in": [{"$type": "$record.runtime"}, ["missing", "null"]]},
                {"$in": [{"$type": "$record.lifecycle.home.native_pool.claim"}, ["missing", "null"]]},
            ]}},
        ]}
    );
}

#[tokio::test]
async fn a_settled_cleanup_names_the_claim() {
    let ctx = context(FencingRollback);
    let post = |uid: &str| Some(doc! {"object": {"uid": uid}});
    let unsent = rollback(&ctx, None);
    let refused = rollback(&ctx, Some(doc! {"refused": true}));
    let observed = rollback(&ctx, post("uid"));
    let ambiguous = rollback(&ctx, post(""));
    let settled = |evidence: &str| GuardSettlement::Settled(evidence.to_owned());
    let own = "k8s-claim-absent:cma-claim-claim:uid:uid";
    for (read, settlement, certified, notified) in [
        (&unsent, settled("any"), true, 0),
        (&refused, settled("any"), true, 0),
        (&observed, settled(own), true, 0),
        (
            &observed,
            settled("k8s-claim-absent:cma-claim-claim:uid:uid-2"),
            false,
            0,
        ),
        (
            &observed,
            settled("k8s-claim-absent:cma-claim-other:uid:uid"),
            false,
            0,
        ),
        (&observed, settled("any"), false, 0),
        (&ambiguous, settled(own), true, 0),
        (
            &ambiguous,
            settled("k8s-claim-absent:cma-claim-claim:uid:"),
            false,
            0,
        ),
        (&ambiguous, settled("any"), false, 0),
        (&unsent, GuardSettlement::Pending, false, 1),
        (&unsent, GuardSettlement::ActivatedPending, false, 1),
        (&unsent, GuardSettlement::NotCurrent, false, 0),
    ] {
        let calls = Cell::new(0);
        let answer = fence_v2_claim_guard_rollback(
            read,
            |now_ms| async move {
                assert!(now_ms > 0);
                Ok(settlement)
            },
            |name| format!("cma-claim-{name}"),
            || calls.set(calls.get() + 1),
        )
        .await;
        assert_eq!((answer, calls.get()), (Ok(certified), notified));
    }
    let failed = fence_v2_claim_guard_rollback(
        &unsent,
        |_| async { Err(SandboxStoreError::Unavailable("driver".into())) },
        |_| panic!("no evidence"),
        || panic!("no cleanup"),
    );
    assert!(unavailable(failed.await));
    assert_eq!(absent_claim_uid(own, "cma-claim-claim"), Some("uid"));
    assert_eq!(absent_claim_uid(own, "claim"), None);
}
