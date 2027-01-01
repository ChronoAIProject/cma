//! Independent fault variants must all execute after an earlier failure.
use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn composed_pair_targeted_and_queue_admissions_retry_leaf_abort() {
    composed_pair_targeted_and_queue_admissions_retry_leaf_abort_case(Kind::Pair).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn composed_pair_targeted_and_queue_admissions_retry_leaf_abort_variant_2() {
    composed_pair_targeted_and_queue_admissions_retry_leaf_abort_case(Kind::Targeted).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn composed_pair_targeted_and_queue_admissions_retry_leaf_abort_variant_3() {
    composed_pair_targeted_and_queue_admissions_retry_leaf_abort_case(Kind::Edit).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn composed_pair_targeted_and_queue_admissions_retry_leaf_abort_variant_4() {
    composed_pair_targeted_and_queue_admissions_retry_leaf_abort_case(Kind::Cancel).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_unknown_and_both_labels_never_replay_or_publish() {
    leaf_unknown_and_both_labels_never_replay_or_publish_case(
        Kind::Ordinary,
        vec!["UnknownTransactionCommitResult"],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_unknown_and_both_labels_never_replay_or_publish_variant_2() {
    leaf_unknown_and_both_labels_never_replay_or_publish_case(
        Kind::Ordinary,
        vec![
            "TransientTransactionError",
            "UnknownTransactionCommitResult",
        ],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_unknown_and_both_labels_never_replay_or_publish_variant_3() {
    leaf_unknown_and_both_labels_never_replay_or_publish_case(
        Kind::Pair,
        vec!["UnknownTransactionCommitResult"],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_unknown_and_both_labels_never_replay_or_publish_variant_4() {
    leaf_unknown_and_both_labels_never_replay_or_publish_case(
        Kind::Pair,
        vec![
            "TransientTransactionError",
            "UnknownTransactionCommitResult",
        ],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_unknown_and_both_labels_never_replay_or_publish_variant_5() {
    leaf_unknown_and_both_labels_never_replay_or_publish_case(
        Kind::Targeted,
        vec!["UnknownTransactionCommitResult"],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_unknown_and_both_labels_never_replay_or_publish_variant_6() {
    leaf_unknown_and_both_labels_never_replay_or_publish_case(
        Kind::Targeted,
        vec![
            "TransientTransactionError",
            "UnknownTransactionCommitResult",
        ],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_unknown_and_both_labels_never_replay_or_publish_variant_7() {
    leaf_unknown_and_both_labels_never_replay_or_publish_case(
        Kind::Edit,
        vec!["UnknownTransactionCommitResult"],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_unknown_and_both_labels_never_replay_or_publish_variant_8() {
    leaf_unknown_and_both_labels_never_replay_or_publish_case(
        Kind::Edit,
        vec![
            "TransientTransactionError",
            "UnknownTransactionCommitResult",
        ],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_unknown_and_both_labels_never_replay_or_publish_variant_9() {
    leaf_unknown_and_both_labels_never_replay_or_publish_case(
        Kind::Cancel,
        vec!["UnknownTransactionCommitResult"],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_unknown_and_both_labels_never_replay_or_publish_variant_10() {
    leaf_unknown_and_both_labels_never_replay_or_publish_case(
        Kind::Cancel,
        vec![
            "TransientTransactionError",
            "UnknownTransactionCommitResult",
        ],
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_retry_refuses_durable_takeover_with_live_local_token() {
    leaf_retry_refuses_durable_takeover_with_live_local_token_case(Kind::Ordinary).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_retry_refuses_durable_takeover_with_live_local_token_variant_2() {
    leaf_retry_refuses_durable_takeover_with_live_local_token_case(Kind::Pair).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_retry_refuses_durable_takeover_with_live_local_token_variant_3() {
    leaf_retry_refuses_durable_takeover_with_live_local_token_case(Kind::Targeted).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_retry_refuses_durable_takeover_with_live_local_token_variant_4() {
    leaf_retry_refuses_durable_takeover_with_live_local_token_case(Kind::Edit).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_retry_refuses_durable_takeover_with_live_local_token_variant_5() {
    leaf_retry_refuses_durable_takeover_with_live_local_token_case(Kind::Cancel).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_retry_exhaustion_is_bounded_without_partial_admission() {
    leaf_retry_exhaustion_is_bounded_without_partial_admission_case(Kind::Ordinary).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_retry_exhaustion_is_bounded_without_partial_admission_variant_2() {
    leaf_retry_exhaustion_is_bounded_without_partial_admission_case(Kind::Pair).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_retry_exhaustion_is_bounded_without_partial_admission_variant_3() {
    leaf_retry_exhaustion_is_bounded_without_partial_admission_case(Kind::Targeted).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_retry_exhaustion_is_bounded_without_partial_admission_variant_4() {
    leaf_retry_exhaustion_is_bounded_without_partial_admission_case(Kind::Edit).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn leaf_retry_exhaustion_is_bounded_without_partial_admission_variant_5() {
    leaf_retry_exhaustion_is_bounded_without_partial_admission_case(Kind::Cancel).await;
}

pub(super) async fn assert_completed_cutoff_reads(
    store: &MongoSandboxStore,
    control: &AdmittedAgentCommand,
) {
    let id = &control.receipt.envelope.command_id;
    let scope = control.scope();
    let filter = doc! {"_id": id.as_str()};
    let original = store
        .agent_commands
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    let saved = original.get_document("turn_cancel_outcome").unwrap();
    let binding = store
        .read_control_receipt(&scope, &control.key_sha256)
        .await
        .unwrap()
        .unwrap()
        .binding;
    let source_filter = doc! {"_id": binding.response_command_id.as_str()};
    let dispatch = control.work.dispatch.as_ref().unwrap();
    let assert_corrupt = async || {
        assert_eq!(
            store.get_command(id).await,
            Err(CommandLedgerError::Corrupt)
        );
        assert_eq!(
            store.get_command_for_read(id).await,
            Err(CommandLedgerError::Corrupt)
        );
        assert_eq!(
            store
                .read_control_receipt(&scope, &control.key_sha256)
                .await,
            Err(CommandLedgerError::Corrupt)
        );
        assert_eq!(
            store.reconcile_command(id).await,
            Err(CommandLedgerError::Corrupt)
        );
    };
    store
        .agent_commands
        .update_one(filter.clone(), doc! {"$unset": {"turn_cancel": ""}})
        .await
        .unwrap();
    assert_corrupt().await;
    store
        .agent_commands
        .replace_one(filter.clone(), original.clone())
        .await
        .unwrap();
    let source = store
        .agent_commands
        .find_one(source_filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(source.get_str("status").unwrap(), "interrupted");
    store
        .agent_commands
        .update_one(
            source_filter.clone(),
            doc! {"$set": {"status": "cancelled", "record.status": "cancelled"}},
        )
        .await
        .unwrap();
    assert_corrupt().await;
    store
        .agent_commands
        .replace_one(source_filter.clone(), source)
        .await
        .unwrap();

    use mongodb::bson::Bson;
    for (field, wrong) in [
        (
            "event_cursor",
            Bson::Int64(i64::try_from(dispatch.operation_sequence).unwrap()),
        ),
        ("op_id", "wrong-operation".into()),
        (
            "turn_sequence",
            (saved.get_i64("turn_sequence").unwrap() + 1).into(),
        ),
        (
            "runtime_generation",
            (saved.get_i64("runtime_generation").unwrap() + 1).into(),
        ),
        ("op_fence", (saved.get_i64("op_fence").unwrap() + 1).into()),
        ("at", "2021-01-01T00:00:00Z".into()),
    ] {
        let mut contradictory = saved.clone();
        contradictory.insert(field, wrong);
        store
            .agent_commands
            .update_one(
                filter.clone(),
                doc! {"$set": {"turn_cancel_outcome": &contradictory}},
            )
            .await
            .unwrap();
        if field == "at" {
            store
                .agent_commands
                .update_one(
                    source_filter.clone(),
                    doc! {"$set": {"interruption": &contradictory}},
                )
                .await
                .unwrap();
        }
        assert_corrupt().await;
        if field == "at" {
            store
                .agent_commands
                .update_one(
                    source_filter.clone(),
                    doc! {"$set": {"interruption": saved}},
                )
                .await
                .unwrap();
        }
    }
    store
        .agent_commands
        .replace_one(filter, original)
        .await
        .unwrap();
    assert_eq!(store.get_command(id).await.unwrap().as_ref(), Some(control));
    assert_eq!(
        store.get_command_for_read(id).await.unwrap(),
        Some((control.clone(), false))
    );
    assert_eq!(
        store
            .read_control_receipt(&scope, &control.key_sha256)
            .await
            .unwrap()
            .unwrap()
            .record,
        *control
    );
    assert_eq!(store.reconcile_command(id).await.unwrap(), *control);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn targeted_interrupt_recovers_failures_from_predecessor_parks() {
    use crate::store::agent_commands::reconcile_park::Reason;
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;
    use layer2_core::sandbox::AgentOperationDelivery;

    let reasons = [
        Reason::StopResponseRuntimeReplaced,
        Reason::StopResponseTurnChanged,
        Reason::StopResponseSourceSettled,
    ];
    let cases = [
        (
            AgentOperationDelivery::PreWriteFailed,
            CommandFailureCode::RuntimeUnavailable,
            "in_progress",
        ),
        (
            AgentOperationDelivery::RuntimeLost,
            CommandFailureCode::RuntimeLost,
            "running",
        ),
    ];
    for (delivery, expected, stored_status) in cases {
        for reason in reasons {
            let f = Fixture::new().await;
            let (prior, control) = pair::dispatch_targeted_interrupt(&f.store).await;
            pair::finish_naturally(&f.store, &prior, false, Some(delivery)).await;
            let id = &control.binding.command_id;
            let pending = f.store.get_command(id).await.unwrap().unwrap();
            seed_predecessor_park(&f.store, &pending, reason.code()).await;
            let updated = f
                .store
                .agent_commands
                .update_one(
                    doc! {"_id": id.as_str()},
                    doc! {"$set": {"status": stored_status, "record.status": stored_status}},
                )
                .await
                .unwrap();
            assert_eq!(updated.matched_count, 1);
            assert!(discovered(&f.store, &pending).await);
            let applied = f.store.reconcile_command(id).await.unwrap();
            assert_eq!(applied.status, AgentResponseStatus::Failed);
            assert_eq!(applied.work.failure.as_ref().unwrap().code, expected);
            assert_eq!(
                f.store.get_command_for_read(id).await.unwrap(),
                Some((applied.clone(), false))
            );
            assert_eq!(f.store.reconcile_command(id).await.unwrap(), applied);
            let row = f
                .store
                .agent_commands
                .find_one(doc! {"_id": id.as_str()})
                .await
                .unwrap()
                .unwrap();
            assert_ne!(
                row.get_document(FIELD).unwrap().get("command_revision"),
                row.get("revision")
            );
            assert!(!discovered(&f.store, &pending).await);
            f.cleanup().await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn targeted_interrupt_preserves_uncertain_predecessor_park() {
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;

    for deferred in [false, true] {
        let f = Fixture::new().await;
        let (prior, control) = if deferred {
            pair::dispatch_targeted_interrupt(&f.store).await
        } else {
            pair::acknowledge_targeted_interrupt(&f.store).await
        };
        let reason = if deferred {
            pair::replace_runtime_generation(&f.store, &prior).await;
            "stop_response_runtime_replaced"
        } else {
            // Execution was observed, so the normal end conflicts with this Stop.
            let observed = layer2_core::sandbox::AgentOperationDelivery::ExecutionObserved;
            pair::finish_naturally(&f.store, &prior, false, Some(observed)).await;
            "stop_response_turn_changed"
        };
        let id = &control.binding.command_id;
        let pending = f.store.get_command(id).await.unwrap().unwrap();
        let marker = seed_predecessor_park(&f.store, &pending, reason).await;
        if deferred {
            retry_after_missing_lane(&f.store, &pending).await;
        }
        assert!(discovered(&f.store, &pending).await);
        let source_filter = doc! {"_id": control.binding.response_command_id.as_str()};
        let lane_filter = doc! {"_id": prior.id.as_str()};
        let budget_filter =
            doc! {"_id": crate::store::budget::turn_key(&prior, control.binding.turn_sequence)};
        let snapshot = async || {
            [
                f.store
                    .agent_commands
                    .find_one(source_filter.clone())
                    .await
                    .unwrap(),
                f.store
                    .agent_command_orders
                    .find_one(lane_filter.clone())
                    .await
                    .unwrap(),
                f.store
                    .model_budget
                    .find_one(budget_filter.clone())
                    .await
                    .unwrap(),
            ]
        };
        let before = snapshot().await;
        assert_eq!(f.store.reconcile_command(id).await.unwrap(), pending);
        assert!(!discovered(&f.store, &pending).await);
        assert_eq!(f.store.reconcile_command(id).await.unwrap(), pending);
        assert_eq!(snapshot().await, before);
        let row = f
            .store
            .agent_commands
            .find_one(doc! {"_id": id.as_str()})
            .await
            .unwrap()
            .unwrap();
        let mut saved = row.get_document(FIELD).unwrap().clone();
        assert_eq!(
            saved.remove("stop_response_failure_checked"),
            Some(true.into())
        );
        assert_eq!(
            saved.remove("stop_response_recheck_reason"),
            Some(reason.into())
        );
        if deferred {
            assert_eq!(saved.get_str("reason").unwrap(), reason);
            assert!(saved.get_bool("parked").unwrap());
        } else {
            assert_eq!(saved, marker);
            crate::store::agent_commands::reconcile_park::recovery::assert_park_retains_cancel_requirement(
                &f.store, &f.admin, &f.admin.database(&f.name), &pending,
            ).await;
        }
        f.cleanup().await;
    }
}
