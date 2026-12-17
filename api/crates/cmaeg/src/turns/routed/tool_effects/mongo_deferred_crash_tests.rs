use super::{
    super::{
        deferred_test_hooks::{self, op_row_id, Point},
        replica_test_fixture::*,
        scheduler::{Disposition, TargetExecutor, WorkItem},
        storage,
        tool_operation::OperationStore,
        tool_reply_store::{Admission, ReplyStore},
        AnswerReceiptLookup,
    },
    mongo_progress_fixture::with_harness,
    *,
};
use crate::delivery::{
    durable::{receipt_for, DurableReply},
    intents::{ConfirmedMessagePart, DeliveryOutcome, IntentReceipt},
};
use cmaeg_core::{ids::MessageRef, seal::MessageRefPayload};
use futures_util::future::BoxFuture;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};

fn guard_row_id(target_id: &str) -> String {
    storage::identifier(&("ordinary-route-reply-guard-v1", target_id))
}

struct NoParent;
impl TargetExecutor for NoParent {
    fn execute<'a>(&'a self, _: &'a WorkItem) -> BoxFuture<'a, Disposition> {
        Box::pin(async { panic!("delayed reply must not dispatch its parent") })
    }
}

fn spawn_sweep(h: &Harness, work: &str) -> tokio::task::JoinHandle<Disposition> {
    let executors: Vec<_> = h
        .nodes
        .iter()
        .zip(&h.tools)
        .map(|(node, t)| {
            node.journal()
                .effect_executor(
                    node.plans(),
                    Arc::new(NoParent),
                    t.replica_effect_executor(),
                )
                .unwrap()
        })
        .collect();
    let item = WorkItem {
        admitted: None,
        identity: h.plan.identity.clone(),
        target_id: work.into(),
    };
    tokio::spawn(async move {
        for exec in executors {
            let disp = exec.execute(&item).await;
            if matches!(disp, Disposition::Settled) {
                return disp;
            }
        }
        Disposition::Retry(Duration::ZERO)
    })
}

async fn next_cmd(h: &mut Harness) -> Box<DurableReply> {
    tokio::time::timeout(
        Duration::from_secs(5),
        super::super::delivery_tests::command(&mut h.rx),
    )
    .await
    .expect("handler enqueued command")
}

async fn recover_sweep(h: &Harness, work: &str) {
    let disp = tokio::time::timeout(Duration::from_secs(5), spawn_sweep(h, work))
        .await
        .expect("recovery sweep completed")
        .unwrap();
    assert!(
        matches!(disp, Disposition::Settled),
        "recovery sweep must settle/retain work, not silently retry"
    );
}

async fn expire_lane_lease_in_mongo(
    h: &Harness,
    journal: &super::super::Journal,
    owner: usize,
    work_id: &str,
) {
    let (lane_id, done, retained) = h.nodes[owner].custody(work_id).await.unwrap();
    assert!(!done, "crashed work must still be incomplete");
    let (mut head, ver) = journal.read::<Value>(&lane_id).await.unwrap().unwrap();
    assert!(head["authority"]["until_ms"].is_i64());
    head["authority"]["until_ms"] = json!(1_i64);
    journal
        .write(&lane_id, &h.plan.identity.owner, retained, &head, Some(ver))
        .await
        .unwrap();
}

async fn expire_claim_in_mongo(h: &Harness, journal: &super::super::Journal, slot: &str) {
    let gid = guard_row_id(&h.target().id);
    let (mut rec, ver) = journal.read::<Value>(&gid).await.unwrap().unwrap();
    rec[slot]["until"] = json!((journal.clock)() - 1);
    let until = h.plan.retained_until;
    journal
        .write(&gid, &h.plan.identity.owner, until, &rec, Some(ver))
        .await
        .unwrap();
}

fn assert_lookup(rendered: &Value, expected: (&str, &str, &str), ctx: &str) {
    assert_eq!(
        (
            rendered["dispatch"].as_str(),
            rendered["outcome"].as_str(),
            rendered["reason"].as_str(),
        ),
        (Some(expected.0), Some(expected.1), Some(expected.2)),
        "{ctx}"
    );
}

async fn lookup_json(h: &Harness, answer: &AcceptedAnswerIdentity) -> Value {
    let channel = h.current.channel.lock().unwrap().clone();
    let lookup = AnswerReceiptLookup {
        channel_id: channel.id.clone(),
        binding_id: h.target().launch.provider.binding_id.clone(),
        event_id: h.plan.identity.event_id.clone(),
        response_id: answer.response_id.clone(),
        item_id: answer.item_id.clone(),
    };
    let result = h.tools[1]
        .accepted_answer_receipt(caller(), &channel, lookup)
        .await
        .unwrap()
        .unwrap()
        .result;
    serde_json::to_value(result).unwrap()
}

fn enable_answer_receipts(h: &mut Harness) {
    for tools in &mut h.tools {
        Arc::get_mut(tools)
            .unwrap()
            .journal
            .accepted_answer_receipts = true;
    }
}

fn partial_receipt(h: &Harness, platform_id: &str) -> IntentReceipt {
    let ev = h.event();
    let payload: MessageRefPayload = serde_json::from_value(json!({
        "channel_id": ev.channel_id, "event_id": ev.event_id,
        "consumer": ev.consumer, "platform_message_id": platform_id,
        "route_id": "telegram:77:42"
    }))
    .unwrap();
    let mut partial = receipt_for(DeliveryOutcome::Unknown {
        reason: "partial_delivery".into(),
    });
    partial.message_parts = vec![ConfirmedMessagePart {
        index: 0,
        message_ref: MessageRef::seal(&payload, &h.database.keys()).unwrap(),
    }];
    partial
}

async fn assert_persisted_before_root(
    journal: &super::super::Journal,
    store: &Store,
    h: &Harness,
    root_id: &str,
    operation: &str,
    expected_outcome: &DeliveryOutcome,
    expected_parts: usize,
) {
    let expected = serde_json::to_value(expected_outcome).unwrap();
    let parts = |r: &Value| {
        r.get("message_parts")
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
    };
    let op_id = op_row_id(&h.target().id, operation);
    let (op_doc, op_ver) = journal.read::<Value>(&op_id).await.unwrap().unwrap();
    assert_eq!(op_ver, 2);
    assert_eq!(op_doc["receipt"]["delivery"], expected);
    assert_eq!(parts(&op_doc["receipt"]), expected_parts);
    let gid = guard_row_id(&h.target().id);
    let (rec_doc, _) = journal.read::<Value>(&gid).await.unwrap().unwrap();
    assert_eq!(rec_doc["tool"]["receipt"]["delivery"], expected);
    assert_eq!(parts(&rec_doc["tool"]["receipt"]), expected_parts);
    let root = store.read(root_id, &h.plan, h.target()).await.unwrap();
    assert!(matches!(root.unwrap().state, model::State::Sending));
}

#[derive(Clone, Copy, Debug)]
enum CrashBoundary {
    /// Persisted Queued Root recovery fixture with no reservation; completes first send on sweep.
    PreReserveQueued,
    /// Handler aborted after ReplyStore reservation and before gate attempt() creates Operation(v1).
    PostReservePreAttempt,
    /// Handler aborted after gate attempt() arms Operation(v1) and before commit/HTTP send.
    PostArmPreHttp,
    /// Part 0 sent and part 1 failed; handler aborted after durable partial receipt, before Root settle.
    MultipartDurablePartialBeforeRoot,
    /// Part 0 sent and part 1 attempted; handler aborted before any partial receipt was persisted.
    MultipartVolatileBeforePersist,
    /// HTTP send committed and counted; handler aborted before Operation/Record receipt persistence.
    PostHttpPreReceipt,
    /// Confirmed receipt durably persisted in Operation and Record; handler aborted before Root settle.
    PostReplyPersistBeforeRoot,
}

impl CrashBoundary {
    const ALL: [Self; 7] = [
        Self::PreReserveQueued,
        Self::PostReservePreAttempt,
        Self::PostArmPreHttp,
        Self::MultipartDurablePartialBeforeRoot,
        Self::MultipartVolatileBeforePersist,
        Self::PostHttpPreReceipt,
        Self::PostReplyPersistBeforeRoot,
    ];
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn delayed_accepted_answer_crash_boundary_matrix_with_transport_counters() {
    for boundary in CrashBoundary::ALL {
        with_harness(|h| {
            Box::pin(async move {
                enable_answer_receipts(h);
                let (owner, _parent) = h.accepted().await;
                let journal = h.nodes[owner].journal();
                let store = Store(journal.clone());
                let answer = AcceptedAnswerIdentity {
                    response_id: "fixture-response".into(),
                    item_id: format!("crash-{boundary:?}"),
                };
                let (operation, _) = answer.operation(h.target(), &message()).unwrap();
                let payload = Payload {
                    capability: h.capability(),
                    caller: caller().key_hash,
                    message: message(),
                };
                let root = store
                    .admit_answer(&h.plan, h.target(), &payload, answer.clone())
                    .await
                    .unwrap();
                journal
                    .ensure_delayed_custody(&h.plan, h.target(), &root.id)
                    .await
                    .unwrap();
                let provider_requests = Arc::new(AtomicUsize::new(0));
                let op_id = op_row_id(&h.target().id, &operation);

                match boundary {
                    CrashBoundary::PreReserveQueued => {
                        assert!(ReplyStore(journal.clone(), None)
                            .load(&h.plan, h.target())
                            .await
                            .unwrap()
                            .tool
                            .is_none());
                        let task = spawn_sweep(h, &root.id);
                        let cmd = next_cmd(h).await;
                        let _permit = cmd.gate.attempt().await.unwrap();
                        assert!(cmd.gate.commit());
                        provider_requests.fetch_add(1, Ordering::SeqCst);
                        cmd.receipt
                            .send(receipt_for(DeliveryOutcome::Confirmed {
                                platform_message_id: Some("queued-first-send".into()),
                            }))
                            .unwrap();
                        let disp = tokio::time::timeout(Duration::from_secs(5), task)
                            .await
                            .unwrap()
                            .unwrap();
                        assert!(matches!(disp, Disposition::Settled));
                    }
                    CrashBoundary::PostReservePreAttempt
                    | CrashBoundary::PostArmPreHttp
                    | CrashBoundary::MultipartVolatileBeforePersist
                    | CrashBoundary::PostHttpPreReceipt => {
                        let task = spawn_sweep(h, &root.id);
                        let cmd = next_cmd(h).await;
                        match boundary {
                            CrashBoundary::PostReservePreAttempt => {
                                assert!(journal.read::<Value>(&op_id).await.unwrap().is_none());
                            }
                            CrashBoundary::PostArmPreHttp => {
                                let _permit = cmd.gate.attempt().await.unwrap();
                                assert!(journal.read::<Value>(&op_id).await.unwrap().is_some());
                            }
                            CrashBoundary::MultipartVolatileBeforePersist => {
                                let _p0 = cmd.gate.attempt().await.unwrap();
                                assert!(cmd.gate.commit());
                                provider_requests.fetch_add(1, Ordering::SeqCst);
                                let _p1 = cmd.gate.attempt().await.unwrap();
                            }
                            CrashBoundary::PostHttpPreReceipt => {
                                let _permit = cmd.gate.attempt().await.unwrap();
                                assert!(cmd.gate.commit());
                                provider_requests.fetch_add(1, Ordering::SeqCst);
                            }
                            _ => unreachable!(),
                        }
                        task.abort();
                        let _ = task.await;
                        drop(cmd);
                        expire_claim_in_mongo(h, &journal, "tool").await;
                        expire_lane_lease_in_mongo(h, &journal, owner, &root.id).await;
                        recover_sweep(h, &root.id).await;
                    }
                    CrashBoundary::MultipartDurablePartialBeforeRoot
                    | CrashBoundary::PostReplyPersistBeforeRoot => {
                        let paused =
                            deferred_test_hooks::install(&operation, Point::AfterReplySettled);
                        let task = spawn_sweep(h, &root.id);
                        let cmd = next_cmd(h).await;
                        let _p0 = cmd.gate.attempt().await.unwrap();
                        assert!(cmd.gate.commit());
                        provider_requests.fetch_add(1, Ordering::SeqCst);
                        let (receipt, expected_parts) = match boundary {
                            CrashBoundary::MultipartDurablePartialBeforeRoot => {
                                let _p1 = cmd.gate.attempt().await.unwrap();
                                (partial_receipt(h, "multipart-part-0"), 1)
                            }
                            CrashBoundary::PostReplyPersistBeforeRoot => (
                                receipt_for(DeliveryOutcome::Confirmed {
                                    platform_message_id: Some("confirmed-pre-root".into()),
                                }),
                                0,
                            ),
                            _ => unreachable!(),
                        };
                        let expected_outcome = receipt.delivery.clone();
                        cmd.receipt.send(receipt).unwrap();
                        tokio::time::timeout(Duration::from_secs(5), paused.reached.notified())
                            .await
                            .expect("handler paused after Operation and Record persistence");
                        assert_persisted_before_root(
                            &journal,
                            &store,
                            h,
                            &root.id,
                            &operation,
                            &expected_outcome,
                            expected_parts,
                        )
                        .await;
                        task.abort();
                        let _ = task.await;
                        drop(paused);
                        expire_lane_lease_in_mongo(h, &journal, owner, &root.id).await;
                        recover_sweep(h, &root.id).await;
                    }
                }

                let final_root = store.read(&root.id, &h.plan, h.target()).await.unwrap();
                let rendered = lookup_json(h, &answer).await;
                let reqs = provider_requests.load(Ordering::SeqCst);
                use CrashBoundary::*;
                let (exp_reqs, exp_settled, exp_lookup) = match boundary {
                    PreReserveQueued | PostReplyPersistBeforeRoot => {
                        (1, true, ("attempted", "confirmed", "platform_confirmed"))
                    }
                    PostReservePreAttempt => (
                        0,
                        true,
                        ("not_dispatched", "rejected", "refused_before_dispatch"),
                    ),
                    PostArmPreHttp => (
                        0,
                        false,
                        ("indeterminate", "unknown", "delivery_unconfirmed"),
                    ),
                    MultipartDurablePartialBeforeRoot => {
                        (1, false, ("attempted", "unknown", "partial_delivery"))
                    }
                    MultipartVolatileBeforePersist | PostHttpPreReceipt => (
                        1,
                        false,
                        ("indeterminate", "unknown", "delivery_unconfirmed"),
                    ),
                };
                assert_eq!(reqs, exp_reqs, "{boundary:?} provider requests");
                let root_state = final_root.unwrap().state;
                let root_ok = if exp_settled {
                    matches!(root_state, model::State::Settled { .. })
                } else {
                    matches!(root_state, model::State::Unknown { receipt: Some(_) })
                };
                assert!(root_ok, "{boundary:?} unexpected final root state");
                assert_lookup(&rendered, exp_lookup, &format!("{boundary:?}"));
                assert!(h.rx.try_recv().is_err(), "{boundary:?}: zero resends");
            })
        })
        .await;
    }
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn retained_eager_layout_and_deferred_recovery_compatibility() {
    // 1. eager=true: simulates a pre-existing eager Operation(v1) persisted via prepare_claim +
    // claim expiry (without running an old binary or live HTTP server); recovery MUST classify
    // Indeterminate/Unknown (never NotDispatched) with zero resends.
    // 2. eager=false: deferred unprepared reservation recovers into a v1 closed_without_prepare
    // tombstone readable by OperationStore::read and public lookup.
    for eager in [true, false] {
        with_harness(|h| {
            Box::pin(async move {
                enable_answer_receipts(h);
                let (owner, parent) = h.accepted().await;
                let journal = h.nodes[owner].journal();
                let replies = ReplyStore(journal.clone(), parent.partition.clone());
                let ops = OperationStore(journal.clone());
                let item_id = if eager {
                    "retained-eager-layout"
                } else {
                    "deferred-unprepared-recovery"
                };
                let ans = AcceptedAnswerIdentity {
                    response_id: "fixture-response".into(),
                    item_id: item_id.into(),
                };
                let (op, hash) = ans.operation(h.target(), &message()).unwrap();
                let op_id = op_row_id(&h.target().id, &op);
                if eager {
                    let claim = match replies
                        .admit_keyed_answer(&h.plan, h.target(), (op.clone(), hash, Some(&ans)))
                        .await
                        .unwrap()
                    {
                        Admission::Claimed(claim) => claim,
                        _ => panic!("expected eager claim"),
                    };
                    ops.prepare_claim(&claim).await.unwrap();
                    expire_claim_in_mongo(h, &journal, "automatic").await;
                } else {
                    let admitted = replies
                        .admit_delayed_answer(&h.plan, h.target(), op.clone(), hash, &ans)
                        .await
                        .unwrap();
                    assert!(matches!(admitted, Admission::Claimed(_)));
                    assert!(journal.read::<Value>(&op_id).await.unwrap().is_none());
                    expire_claim_in_mongo(h, &journal, "tool").await;
                }
                let record = replies.load(&h.plan, h.target()).await.unwrap();
                let attempt = if eager {
                    record.automatic.as_ref().unwrap()
                } else {
                    record.tool.as_ref().unwrap()
                };
                let recovered = ops
                    .recover_answer(&parent.partition, &record, attempt)
                    .await
                    .unwrap()
                    .expect("recovered receipt");
                let rendered = lookup_json(h, &ans).await;
                if eager {
                    assert!(matches!(
                        recovered.delivery,
                        DeliveryOutcome::Unknown { .. }
                    ));
                    assert_lookup(
                        &rendered,
                        ("indeterminate", "unknown", "delivery_unconfirmed"),
                        "eager",
                    );
                } else {
                    let exp = DeliveryOutcome::Rejected {
                        reason: "accepted_answer_reservation_interrupted".into(),
                    };
                    assert_eq!(recovered.delivery, exp);
                    assert_eq!(journal.read::<Value>(&op_id).await.unwrap().unwrap().1, 1);
                    assert_lookup(
                        &rendered,
                        ("not_dispatched", "rejected", "refused_before_dispatch"),
                        "deferred",
                    );
                }
                assert!(h.rx.try_recv().is_err());
            })
        })
        .await;
    }
}
