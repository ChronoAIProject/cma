use super::{
    super::{
        deferred_test_hooks,
        replica_test_fixture::*,
        scheduler::{Disposition, TargetExecutor, WorkItem},
        storage,
        tool_reply_store::ReplyStore,
        AnswerReceiptLookup,
    },
    mongo_progress_fixture::{sweep, with_harness},
    *,
};
use crate::delivery::{durable::receipt_for, intents::DeliveryOutcome};
use futures_util::future::BoxFuture;
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::sync::Notify;

fn op_row_id(target_id: &str, operation: &str) -> String {
    storage::identifier(&("ordinary_route_tool_operation_v1", target_id, operation))
}

struct NoParent;
impl TargetExecutor for NoParent {
    fn execute<'a>(&'a self, _: &'a WorkItem) -> BoxFuture<'a, Disposition> {
        Box::pin(async { panic!("delayed reply must not dispatch its parent") })
    }
}

fn build_executors(h: &Harness) -> Vec<Arc<dyn TargetExecutor>> {
    h.nodes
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
        .collect()
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn delayed_handler_timeouts_normalize_across_all_projections_and_replay() {
    for arm_first in [false, true] {
        with_harness(|h| {
            Box::pin(async move {
                for tools in &mut h.tools {
                    Arc::get_mut(tools)
                        .unwrap()
                        .journal
                        .accepted_answer_receipts = true;
                }
                let (owner, _parent) = h.accepted().await;
                let journal = h.nodes[owner].journal();
                let answer = AcceptedAnswerIdentity {
                    response_id: "fixture-response".into(),
                    item_id: if arm_first {
                        "delayed_timeout_after_arm"
                    } else {
                        "delayed_timeout_pre_attempt"
                    }
                    .into(),
                };
                let (operation, _) = answer.operation(h.target(), &message()).unwrap();
                let work = model::work_id(&operation);
                let deadline = deferred_test_hooks::arm_deadline(&operation);
                let capability = h.capability();
                let tools = h.tools[1].clone();
                let submit = tokio::spawn({
                    let (answer, capability) = (answer.clone(), capability.clone());
                    async move {
                        tools
                            .reply_delayed_answer(caller(), &capability, answer, message())
                            .await
                    }
                });
                let store = Store(journal.clone());
                tokio::time::timeout(Duration::from_secs(5), async {
                    while store
                        .read(&work, &h.plan, h.target())
                        .await
                        .unwrap()
                        .is_none()
                    {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();

                let executors = build_executors(h);
                let work_item = WorkItem {
                    admitted: None,
                    identity: h.plan.identity.clone(),
                    target_id: work.clone(),
                };
                let handler_done = Arc::new(Notify::new());
                let provider_sends = Arc::new(AtomicUsize::new(0));
                let op_id = op_row_id(&h.target().id, &operation);
                let ((), late_ok) = tokio::join!(
                    async {
                        for exec in &executors {
                            if matches!(exec.execute(&work_item).await, Disposition::Settled) {
                                break;
                            }
                        }
                        handler_done.notify_one();
                    },
                    async {
                        let cmd = tokio::time::timeout(
                            Duration::from_secs(5),
                            super::super::delivery_tests::command(&mut h.rx),
                        )
                        .await
                        .expect("delayed command arrived");
                        if arm_first {
                            let _permit = cmd.gate.attempt().await.unwrap();
                            assert!(journal
                                .read::<serde_json::Value>(&op_id)
                                .await
                                .unwrap()
                                .is_some());
                        }
                        deadline.fire();
                        // Hold surviving worker until Handler's real timeout closes & settles.
                        tokio::time::timeout(Duration::from_secs(5), handler_done.notified())
                            .await
                            .expect("handler timed out and settled");
                        let allowed = if arm_first {
                            cmd.gate.commit()
                        } else {
                            cmd.gate.attempt().await.is_ok()
                        };
                        if allowed {
                            provider_sends.fetch_add(1, Ordering::SeqCst);
                        }
                        allowed
                    }
                );
                assert!(!late_ok, "surviving worker must be refused after timeout");
                assert_eq!(provider_sends.load(Ordering::SeqCst), 0);
                let _ = submit.await.unwrap();

                let expected = DeliveryOutcome::Rejected {
                    reason: "delayed_reply_deadline_before_dispatch".into(),
                };
                // 1. Operation row version & outcome
                let (op_doc, op_ver) = journal
                    .read::<serde_json::Value>(&op_id)
                    .await
                    .unwrap()
                    .expect("Operation persisted");
                assert_eq!(op_ver, if arm_first { 2 } else { 1 });
                assert_eq!(
                    op_doc["receipt"]["delivery"],
                    serde_json::to_value(&expected).unwrap()
                );
                // 2. ReplyStore Record projection
                let record = ReplyStore(journal.clone(), None)
                    .load(&h.plan, h.target())
                    .await
                    .unwrap();
                assert_eq!(
                    record
                        .tool
                        .as_ref()
                        .unwrap()
                        .receipt
                        .as_ref()
                        .unwrap()
                        .delivery,
                    expected
                );
                // 3. Delayed Root projection
                let root = store
                    .read(&work, &h.plan, h.target())
                    .await
                    .unwrap()
                    .unwrap();
                assert!(matches!(
                    root.state,
                    model::State::Settled { ref receipt } if receipt.delivery == expected
                ));
                // 4. Public AnswerReceiptResult lookup
                let channel = h.current.channel.lock().unwrap().clone();
                let rendered = serde_json::to_value(
                    h.tools[0]
                        .accepted_answer_receipt(
                            caller(),
                            &channel,
                            AnswerReceiptLookup {
                                channel_id: channel.id.clone(),
                                binding_id: h.target().launch.provider.binding_id.clone(),
                                event_id: h.plan.identity.event_id.clone(),
                                response_id: answer.response_id.clone(),
                                item_id: answer.item_id.clone(),
                            },
                        )
                        .await
                        .unwrap()
                        .unwrap()
                        .result,
                )
                .unwrap();
                assert_eq!(rendered["dispatch"], "not_dispatched");
                assert_eq!(rendered["outcome"], "rejected");
                assert_eq!(rendered["reason"], "refused_before_dispatch");
                // 5. Restart / repeat replay returns exact normalized rejection with 0 sends.
                sweep(h, &work).await;
                let replay = h.tools[0]
                    .reply_delayed_answer(caller(), &capability, answer, message())
                    .await
                    .unwrap();
                assert_eq!(replay.delivery, expected);
                assert_eq!(provider_sends.load(Ordering::SeqCst), 0);
                assert!(h.rx.try_recv().is_err());
            })
        })
        .await;
    }
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn delayed_accepted_answer_category_b_confirmed_through_handler() {
    with_harness(|h| {
        Box::pin(async move {
            for tools in &mut h.tools {
                Arc::get_mut(tools)
                    .unwrap()
                    .journal
                    .accepted_answer_receipts = true;
            }
            let (owner, _parent) = h.accepted().await;
            let journal = h.nodes[owner].journal();
            let answer = AcceptedAnswerIdentity {
                response_id: "fixture-response".into(),
                item_id: "handler-cat-b".into(),
            };
            let (operation, _) = answer.operation(h.target(), &message()).unwrap();
            let work = model::work_id(&operation);
            let capability = h.capability();
            let tools = h.tools[1].clone();
            let submit = tokio::spawn({
                let (answer, capability) = (answer.clone(), capability.clone());
                async move {
                    tools
                        .reply_delayed_answer(caller(), &capability, answer, message())
                        .await
                }
            });
            let store = Store(journal.clone());
            tokio::time::timeout(Duration::from_secs(5), async {
                while store
                    .read(&work, &h.plan, h.target())
                    .await
                    .unwrap()
                    .is_none()
                {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            let op_id = op_row_id(&h.target().id, &operation);
            let work_item = WorkItem {
                admitted: None,
                identity: h.plan.identity.clone(),
                target_id: work.clone(),
            };
            let executors = build_executors(h);
            let provider_sends = Arc::new(AtomicUsize::new(0));
            let ((), ()) = tokio::join!(
                async {
                    for exec in &executors {
                        if matches!(exec.execute(&work_item).await, Disposition::Settled) {
                            break;
                        }
                    }
                },
                async {
                    let cmd = tokio::time::timeout(
                        Duration::from_secs(5),
                        super::super::delivery_tests::command(&mut h.rx),
                    )
                    .await
                    .expect("delayed command arrived");
                    assert!(journal
                        .read::<serde_json::Value>(&op_id)
                        .await
                        .unwrap()
                        .is_none());
                    assert!(
                        cmd.gate.commit(),
                        "Category B commit succeeds before attempt"
                    );
                    let _permit = cmd.gate.attempt().await.unwrap();
                    assert!(journal
                        .read::<serde_json::Value>(&op_id)
                        .await
                        .unwrap()
                        .is_some());
                    provider_sends.fetch_add(1, Ordering::SeqCst);
                    cmd.receipt
                        .send(receipt_for(DeliveryOutcome::Confirmed {
                            platform_message_id: Some("delayed-cat-b-ok".into()),
                        }))
                        .unwrap();
                }
            );
            let _ = submit.await.unwrap();
            assert_eq!(provider_sends.load(Ordering::SeqCst), 1);
            let root = store
                .read(&work, &h.plan, h.target())
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(root.state, model::State::Settled { .. }));
            let channel = h.current.channel.lock().unwrap().clone();
            let rendered = serde_json::to_value(
                h.tools[0]
                    .accepted_answer_receipt(
                        caller(),
                        &channel,
                        AnswerReceiptLookup {
                            channel_id: channel.id.clone(),
                            binding_id: h.target().launch.provider.binding_id.clone(),
                            event_id: h.plan.identity.event_id.clone(),
                            response_id: answer.response_id,
                            item_id: answer.item_id,
                        },
                    )
                    .await
                    .unwrap()
                    .unwrap()
                    .result,
            )
            .unwrap();
            assert_eq!(rendered["dispatch"], "attempted");
            assert_eq!(rendered["outcome"], "confirmed");
            assert_eq!(rendered["reason"], "platform_confirmed");
        })
    })
    .await;
}
