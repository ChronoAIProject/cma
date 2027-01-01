use super::operation_phase::Unanswered;
use super::retained_revive_readback::{revive, unreachable_session};
use cma_core_store::sandbox_transactions::operation_completion::validate_terminal_update;
use cma_core_store::sandbox_transactions::operation_completion_rules::{
    terminal_answer, terminal_replay, TerminalAnswer,
};
use cma_core_store::sandbox_transactions::operation_phase::CAUSE;
use cma_core_store::sandbox_transactions::recovery_pause::{
    recovery_pause_identity, recovery_pause_key, recovery_pause_lookup, recovery_pause_successor,
    RecoveryPauseHandoff,
};
use cma_core_store::sandbox_transactions::ApplyError;
use cma_kit_mongo::guarded::TransitionOutcome;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    QuiescenceTarget, RollbackCause,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::SandboxRecoveryPause;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::Client;
use sha2::{Digest, Sha256};

fn rollback(kind: MajorOpKind) -> OperationContext {
    let mut ctx = revive();
    ctx.lease.op_kind = kind;
    ctx.lease.phase = OpExecPhase::FencingRollback;
    ctx
}

fn authority(ctx: &OperationContext) -> QuiescenceAuthority {
    QuiescenceAuthority {
        action_key: ctx.quiescence_key().as_str().to_owned(),
        runtime_generation: ctx.runtime_generation,
        owner_member: ctx.lease.owner_member.clone(),
        owner_epoch: ctx.owner_epoch,
    }
}

pub(super) fn fenced(ctx: &OperationContext) -> QuiescenceProof {
    let evidence = QuiescenceEvidence::Allocation {
        authority: authority(ctx),
        target: ctx.quiescence_target.clone(),
        late_requests_fenced: true,
        inventory_complete: true,
        surviving_pods: 0,
    };
    QuiescenceProof::confirm(ctx, evidence).unwrap()
}

fn invalid<T>(text: &'static str) -> Result<T, SandboxStoreError> {
    Err(SandboxStoreError::InvalidTransaction(text))
}

/// The receipt digest of a write, stated without the code under test.
fn digest(source: Document, condition: Document, mutation: Document, companions: Document) -> Bson {
    let encoded = bson::serialize_to_vec(&doc! {
        "source": source,
        "condition": condition,
        "mutation": mutation,
        "companions": companions,
    });
    format!("{:x}", Sha256::digest(encoded.unwrap())).into()
}

#[tokio::test]
async fn a_terminal_write_ends_only_the_held_phase() {
    let store = Unanswered::new(None).await;
    let phases = store.phases();
    let active = || doc! {"$set": {"status": "active"}};
    let late = rollback(MajorOpKind::ReviveSandbox);
    let disagrees = "terminal phase disagrees with custody";
    let commit = phases.prepare_phase_c(&late, active(), doc! {});
    assert_eq!(commit.map(|_| ()), invalid(disagrees));
    // The phase is judged before the update.
    let commit = phases.prepare_phase_c(&late, doc! {"$rename": 1}, doc! {});
    assert_eq!(commit.map(|_| ()), invalid(disagrees));
    let rolled_back = phases.prepare_phase_r(
        &late,
        fenced(&late),
        RollbackCause::Deadline,
        doc! {"$set": {"status": "failed"}},
        doc! {},
    );
    assert!(rolled_back.is_ok());
}

#[tokio::test]
async fn a_rollback_needs_its_own_proof_first() {
    let store = Unanswered::new(None).await;
    let phases = store.phases();
    let prepare = |ctx: &OperationContext, proof, status: &str| {
        let mutation = doc! {"$set": {"status": status}};
        phases
            .prepare_phase_r(ctx, proof, RollbackCause::Deadline, mutation, doc! {})
            .map(|_| ())
    };
    let mut pause = rollback(MajorOpKind::PauseSandbox);
    let fenced_pause = fenced(&pause);
    let not_retained = invalid("Pause cancellation requires the original live runtime");
    assert_eq!(
        prepare(&pause, fenced_pause.clone(), "active"),
        not_retained
    );
    assert_eq!(prepare(&pause, fenced_pause.clone(), "failed"), Ok(()));
    // The proof of another epoch is refused before the runtime is judged.
    pause.owner_epoch += 1;
    assert_eq!(
        prepare(&pause, fenced_pause, "active"),
        invalid("rollback proof does not match current authority")
    );

    pause.quiescence_target = QuiescenceTarget::RetainedRuntime {
        runtime_id: "runtime-a".into(),
        boot_id: "boot-a".into(),
        home_identity: "home-a".into(),
    };
    let alive = QuiescenceEvidence::RetainedRuntime {
        authority: authority(&pause),
        runtime_id: "runtime-a".into(),
        boot_id: "boot-a".into(),
        home_identity: "home-a".into(),
        suspend_dispatch_closed: true,
        original_runtime_ready: true,
    };
    let alive = QuiescenceProof::confirm(&pause, alive).unwrap();
    assert_eq!(prepare(&pause, alive, "active"), Ok(()));
    let revive = rollback(MajorOpKind::ReviveSandbox);
    assert_eq!(prepare(&revive, fenced(&revive), "active"), Ok(()));
}

#[tokio::test]
async fn a_terminal_write_leaves_the_in_flight_status() {
    let store = Unanswered::new(None).await;
    let prepare = |mutation| {
        let write = store.phases().prepare_phase_c(&revive(), mutation, doc! {});
        write.map(|_| ())
    };
    let kept = invalid("phase publication must leave the operation's in-flight status");
    assert_eq!(prepare(doc! {"$set": {"status": "reviving"}}), kept);
    assert_eq!(prepare(doc! {"$set": {"other": 1}}), kept);
    assert_eq!(
        prepare(doc! {"$unset": {"status": ""}}),
        invalid("phase publication has no fields")
    );
    assert_eq!(prepare(doc! {"$set": {"status": "active"}}), Ok(()));
}

#[tokio::test]
async fn a_commit_records_its_status_phase_and_receipt() {
    let store = Unanswered::new(None).await;
    let phases = store.phases();
    let ctx = revive();
    let source = phases.filters(&ctx, OpExecPhase::Executing, true).unwrap();
    let before_deadline =
        doc! { "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] } };
    for (fields, stored) in [
        (
            doc! {"status": "active", "record": {"status": "reviving", "name": "a"}},
            doc! {"status": "active", "record": {"status": "active", "name": "a"}, "op_committed_phase": "executing"},
        ),
        (
            doc! {"status": "active"},
            doc! {"status": "active", "record.status": "active", "op_committed_phase": "executing"},
        ),
    ] {
        let write = phases
            .prepare_phase_c(&ctx, doc! {"$set": fields}, doc! {"agents": 1})
            .unwrap();
        let receipt = doc! {
            "op_fence": 1_i64,
            "sha256": digest(
                source.clone(),
                before_deadline.clone(),
                doc! {"$set": stored.clone()},
                doc! {"agents": 1},
            ),
        };
        assert_eq!(
            write.replay(),
            &doc! {
                "_id": ctx.resource_id(),
                "op_lease.op_fence": 1_i64,
                "op_lease.op_id": "revive-a",
                "op_lease.op_kind": "revive_sandbox",
                "op_terminal_result": {"$eq": receipt.clone(), "$not": {"$type": "array"}},
            }
        );
        let mut published = stored;
        published.insert("op_terminal_result", receipt);
        assert_eq!(write.mutation(), &doc! {"$set": published});
    }
}

#[tokio::test]
async fn a_create_rollback_drops_its_retry_outside_the_digest() {
    let store = Unanswered::new(None).await;
    let phases = store.phases();
    let ctx = rollback(MajorOpKind::ProvisionSandbox);
    let fields = doc! {"status": "failed"};
    let cause = RollbackCause::EffectRefused;
    let write = phases
        .prepare_create_rollback(&ctx, fenced(&ctx), cause, fields.clone(), doc! {})
        .unwrap();
    let plain = phases
        .prepare_phase_r(&ctx, fenced(&ctx), cause, doc! {"$set": fields}, doc! {})
        .unwrap();
    let set = |write: &Document| write.get_document("$set").unwrap().clone();
    assert_eq!(set(write.mutation()), set(plain.mutation()));
    assert_eq!(plain.mutation().len(), 1);
    assert_eq!(
        write.mutation().get_document("$unset").ok(),
        Some(&doc! { "op_retry_at_ms": "", "op_attempt": "" })
    );
    let recorded = set(write.mutation());
    assert_eq!(
        recorded.get_str("op_committed_phase").ok(),
        Some("fencing_rollback")
    );
    assert_eq!(
        recorded.get("op_rollback_proof"),
        Some(&bson::serialize_to_bson(fenced(&ctx).observation()).unwrap())
    );
    let mut digested = recorded;
    digested.remove("op_terminal_result");
    let mut replay = plain.replay().clone();
    assert_eq!(
        replay
            .get_document("op_terminal_result")
            .and_then(|expected| expected.get_document("$eq"))
            .unwrap()
            .get("sha256"),
        Some(&digest(
            phases
                .filters(&ctx, OpExecPhase::FencingRollback, true)
                .unwrap(),
            doc! { "op_rollback_cause": "effect_refused" },
            doc! {"$set": digested},
            doc! {},
        ))
    );
    // Only the Create receipt also requires the failed terminal.
    replay.insert(
        "$expr",
        doc! { "$and": [
            { "$eq": ["$status", "failed"] },
            { "$eq": ["$record.status", "failed"] },
            { "$eq": ["$op_lease.phase", "fencing_rollback"] },
        ] },
    );
    assert_eq!(write.replay(), &replay);
}

#[tokio::test]
#[ignore = "requires disposable Mongo fixture"]
async fn only_a_receipt_document_is_replayed() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI");
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!("cma_receipt_{}", uuid::Uuid::new_v4().simple()));
    let rows = database.collection::<Document>("sandboxes");
    let store = Unanswered::new(None).await;
    let ctx = revive();
    let write = store
        .phases()
        .prepare_phase_c(&ctx, doc! {"$set": {"status": "active"}}, doc! {})
        .unwrap();
    let receipt = write
        .mutation()
        .get_document("$set")
        .and_then(|fields| fields.get_document("op_terminal_result"))
        .unwrap()
        .clone();
    let stored = [
        (Bson::from(receipt.clone()), 1),
        (Bson::from(vec![receipt.clone()]), 0),
        (Bson::from(vec![doc! {}, receipt.clone()]), 0),
    ];
    for (result, found) in stored {
        let row = doc! {
            "_id": ctx.resource_id(),
            "op_lease": {"op_fence": 1_i64, "op_id": "revive-a", "op_kind": "revive_sandbox"},
            "op_terminal_result": &result,
        };
        rows.insert_one(row).await.unwrap();
        let equal = rows.count_documents(doc! {"op_terminal_result": &receipt});
        assert_eq!(equal.await.unwrap(), 1, "{result}");
        let replayed = rows.count_documents(write.replay().clone());
        assert_eq!(replayed.await.unwrap(), found, "{result}");
        rows.delete_many(doc! {}).await.unwrap();
    }
    database.drop().await.unwrap();
}

#[test]
fn a_terminal_update_keeps_the_authority() {
    let supported = doc! {
        "$set": {"status": "active", "record.op_lease": 1},
        "$unset": {"op_retry_at_ms": ""},
        "$inc": {"revision": 1},
        "$addToSet": {"events": 1},
        "$pull": {"events": 2},
    };
    assert_eq!(validate_terminal_update(&supported), Ok(()));
    let altered = invalid("terminal update alters operation authority");
    for field in [
        "_id",
        "op_lease",
        "op_lease.op_fence",
        "op_terminal_result",
        "op_committed_phase",
        "op_rollback_proof",
        CAUSE,
    ] {
        let update = doc! {"$set": {"status": "active"}, "$unset": {"other": "", field: ""}};
        assert_eq!(validate_terminal_update(&update), altered, "{field}");
    }
    let unsupported = invalid("unsupported terminal update operator");
    let shape = invalid("expected terminal update operators");
    let judged = validate_terminal_update;
    assert_eq!(judged(&doc! {"$push": {"_id": 1}}), unsupported);
    assert_eq!(judged(&doc! {"$push": 1}), shape);
    // The first refused operator decides.
    assert_eq!(judged(&doc! {"$push": {"a": 1}, "$set": 1}), unsupported);
    assert_eq!(judged(&doc! {"$set": {"_id": 1}, "$push": 1}), altered);
}

#[test]
fn only_the_exact_receipt_is_a_replay() {
    let settled = TerminalAnswer::Settled;
    assert_eq!(
        terminal_answer(TransitionOutcome::Applied),
        settled(Confirmed::Applied(()))
    );
    assert_eq!(
        terminal_answer(TransitionOutcome::StaleFence),
        settled(Confirmed::StaleFence)
    );
    assert_eq!(
        terminal_answer(TransitionOutcome::Superseded),
        TerminalAnswer::ReadReceipt
    );
    assert_eq!(terminal_replay(Some(doc! {})), Confirmed::Replayed(()));
    assert_eq!(terminal_replay::<Document>(None), Confirmed::Superseded);
}

#[tokio::test]
async fn an_unanswered_terminal_write_publishes_nothing() {
    let store = Unanswered::new(None).await;
    let phases = store.phases();
    let write = phases
        .prepare_phase_c(&revive(), doc! {"$set": {"status": "active"}}, doc! {})
        .unwrap();
    let (_, _, mut session) = unreachable_session().await;
    let published = phases
        .publish_terminal_in_session(&write, &mut session)
        .await;
    assert!(matches!(published, Err(ApplyError::Driver(_))));
    assert_eq!(store.transitions(), 1);
}

#[tokio::test]
async fn an_unread_receipt_confirms_no_commit() {
    let store = Unanswered::with_receipts().await;
    let phases = store.phases();
    let write = phases
        .prepare_phase_c(&revive(), doc! {"$set": {"status": "active"}}, doc! {})
        .unwrap();
    let (_, _, session) = unreachable_session().await;
    let lost = mongodb::error::Error::custom("no reply");
    assert_eq!(
        phases.confirm_terminal_commit(&session, &write, lost).await,
        Err(SandboxStoreError::Unavailable("unread receipt".into()))
    );
    assert_eq!(store.receipts(), [write.replay().clone()]);
}

pub(super) fn update(kind_phase: OpExecPhase) -> OperationContext {
    let mut ctx = revive();
    ctx.lease.op_kind = MajorOpKind::UpdateSandboxImage;
    ctx.lease.phase = kind_phase;
    ctx
}

pub(super) fn handoff<'a>(
    dispatch: &'a Document,
    rollback: Option<(&'a QuiescenceProof, RollbackCause)>,
) -> RecoveryPauseHandoff<'a, Document> {
    RecoveryPauseHandoff {
        generation: 7,
        runtime_id: "runtime-a",
        boot_id: "boot-a",
        dispatch_sha256: "dispatch",
        dispatch,
        receipt_sha256: "receipt",
        rollback,
    }
}

#[test]
fn a_rolled_back_update_needs_its_own_proof() {
    let dispatch = doc! {"runtime_id": "runtime-a"};
    let mut ctx = update(OpExecPhase::FencingRollback);
    let proof = fenced(&ctx);
    let cause = RollbackCause::Deadline;
    let receipt = recovery_pause_lookup(&ctx, handoff(&dispatch, Some((&proof, cause))));
    let receipt = receipt.unwrap();
    assert_eq!(
        receipt.get_document("op_image_update_anchor_dispatch").ok(),
        Some(&dispatch)
    );
    assert!(!receipt.contains_key("op_image_update_target_dispatch"));
    let field = |name: &str| {
        receipt
            .get(format!("op_image_update_result.{name}"))
            .cloned()
    };
    assert_eq!(field("rollback"), Some(true.into()));
    assert_eq!(field("recovery_rollback_cause"), Some("deadline".into()));
    assert_eq!(
        field("recovery_rollback_proof"),
        Some(bson::serialize_to_bson(proof.observation()).unwrap())
    );
    ctx.owner_epoch += 1;
    let foreign = recovery_pause_lookup(&ctx, handoff(&dispatch, Some((&proof, cause))));
    assert!(matches!(
        foreign,
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
}

#[test]
fn a_pause_receipt_names_the_next_fence() {
    let dispatch = doc! {"runtime_id": "runtime-a"};
    let mut ctx = update(OpExecPhase::Executing);
    let pause = SandboxRecoveryPause {
        notice: Some("later".into()),
    };
    let identity = recovery_pause_identity(&ctx, &pause).unwrap();
    assert_eq!(
        identity,
        doc! {"operation_id": recovery_pause_key(&ctx), "origin_fence": 2_i64, "notice": "later"}
    );
    let receipt = recovery_pause_successor(&ctx, handoff(&dispatch, None), &pause);
    let receipt = receipt.unwrap().into_predicate();
    assert_eq!(
        receipt.get_document("op_image_update_target_dispatch").ok(),
        Some(&dispatch)
    );
    assert!(!receipt.contains_key("op_image_update_anchor_dispatch"));
    assert_eq!(
        receipt.get_str("op_lease.op_id").ok(),
        Some(recovery_pause_key(&ctx).as_str())
    );
    let exact = receipt.get_document("$expr").unwrap().get_array("$and");
    let exact = exact.unwrap();
    for term in [
        doc! { "$eq": ["$op_image_update_result.write_fence", {"$literal": 1_i64}] },
        doc! { "$in": [{"$type": "$op_image_update_result.write_fence"}, ["int", "long"]] },
        doc! { "$eq": ["$op_image_update_result.recovery_pause.origin_fence", {"$literal": 2_i64}] },
        doc! { "$gte": ["$op_lease.op_fence", 2_i64] },
        doc! { "$eq": ["$op_image_update_result.recovery_pause", {"$literal": identity}] },
    ] {
        assert!(exact.contains(&Bson::Document(term.clone())), "{term}");
    }
    // Text is compared, but its type needs no check of its own.
    let typed = doc! { "$in": [{"$type": "$op_image_update_result.boot_id"}, ["int", "long"]] };
    assert!(!exact.contains(&Bson::Document(typed)));

    ctx.lease.op_fence = u64::MAX;
    assert!(matches!(
        recovery_pause_identity(&ctx, &pause),
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    ));
}

#[tokio::test]
async fn an_attempt_is_answered_only_after_its_abort() {
    let store = Unanswered::new(None).await;
    for known in [
        Ok(Err(Confirmed::StaleFence)),
        Ok(Err(Confirmed::Superseded)),
        Ok(Err(Confirmed::Replayed(()))),
        Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    ] {
        let (_, _, mut session) = unreachable_session().await;
        let ended = store.phases().finish_terminal(&mut session, known).await;
        assert!(matches!(ended, Err(SandboxStoreError::Unavailable(_))));
    }
}
