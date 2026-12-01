//! Faults reach current admission fences without restoring foreground ownership.
//! Composed commands retain their original resource revisions after known aborts.
use crate::store::sandbox_maintenance::mongo_integration_tests::fixture;
use crate::store::sandbox_mongo::MongoSandboxStore;
use crate::store::sandbox_mongo_integration_tests::command_ledger_tests::{
    record, work_tests::live_request,
};
use futures_util::FutureExt;
use futures_util::TryStreamExt;
use layer2_core::sandbox::{agent_io::*, store::*, Agent, Sandbox};
use layer2_core::AgentId;
use mongodb::bson::{doc, Document};
use std::time::Duration;
#[path = "typed_fence/fixture.rs"]
mod fixture;
#[path = "typed_fence/pair.rs"]
mod pair;
#[path = "typed_fence/scenarios.rs"]
mod scenarios;
use fixture::{assert_attempts, Fixture};
use scenarios::{Kind, Outcome, Request};

async fn exercise(kind: Kind, failures: usize, labels: &[&str], stale: bool) {
    let mut f = Fixture::new().await;
    let outcome =
        std::panic::AssertUnwindSafe(exercise_inner(&mut f, kind, failures, labels, stale))
            .catch_unwind()
            .await;
    // Also release the owned database on an assertion panic or bounded deadline.
    let _ = f.clear().await;
    f.cleanup().await;
    if let Err(panic) = outcome {
        std::panic::resume_unwind(panic);
    }
}
async fn exercise_inner(
    f: &mut Fixture,
    kind: Kind,
    failures: usize,
    labels: &[&str],
    stale: bool,
) {
    let (id, request) = Request::prepare(&f.store, kind).await;
    let authority = f.own(&id).await;
    let mut before = snapshot(&f.store).await;
    let old_agent = f.store.get_agent(&id).await.unwrap().unwrap();
    f.arm(failures, labels, stale, 1);
    let start = tokio::time::Instant::now();
    let mut tasks = tokio::task::JoinSet::new();
    tasks.spawn({
        let store = f.store.clone();
        let (authority, request) = (authority.clone(), request.clone());
        async move { authority.run(request.run(&store)).await }
    });
    if stale {
        f.takeover(&authority).await;
        let original = before[0]
            .iter_mut()
            .find(|row| row.get_str("_id").ok() == Some(id.as_str()))
            .unwrap();
        original.insert("revision", old_agent.revision as i64 + 1);
        original
            .get_document_mut("record")
            .unwrap()
            .insert("revision", old_agent.revision as i64 + 1);
    }
    let completed = tokio::time::timeout(Duration::from_secs(10), tasks.join_next()).await;
    if completed.is_err() {
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
    let elapsed = start.elapsed();
    let (hits, commands, observed) = f.clear().await;
    let after = snapshot(&f.store).await;
    let new_agent = f.store.get_agent(&id).await.unwrap().unwrap();
    // Outer unwind handling drops the database even when the assertions fail.
    let result = completed
        .expect("bounded admission")
        .unwrap()
        .unwrap()
        .unwrap();
    let unknown = labels.contains(&"UnknownTransactionCommitResult");
    let attempts = commands
        .iter()
        .filter(|c| matches!(c.get_bool("startTransaction"), Ok(true)))
        .count();
    assert_attempts(&commands, attempts);
    assert_eq!(
        observed.len(),
        hits,
        "each injected leaf failure must reach the driver monitor"
    );
    assert!(observed
        .iter()
        .all(|(_, code, transient, uncertain)| *code == 112
            && *transient == labels.contains(&"TransientTransactionError")
            && *uncertain == unknown));
    assert_eq!(
        new_agent.conversation, old_agent.conversation,
        "admission cannot execute a native turn"
    );
    if failures == 1 && !unknown && !stale {
        assert!(matches!(
            result.expect("known-aborted leaf fence must retry in a fresh transaction"),
            Outcome::Reserved | Outcome::QueuedInput(QueuedInputOutcome::Applied(_))
        ));
        assert_eq!(hits, 1);
        assert_eq!(attempts, 2);
        assert_eq!(after[2].len(), before[2].len() + request.added_commands());
        if matches!(kind, Kind::Pair | Kind::Targeted) {
            let admitted = after[2]
                .iter()
                .find(|row| row.contains_key("turn_cancel"))
                .expect("a confirmed targeted interrupt keeps its fenced receipt");
            let receipt = admitted.get_document("turn_cancel").unwrap();
            let fence = receipt.get_i64("fence").unwrap();
            assert_eq!(fence, 1);
            assert_eq!(receipt.get_i64("runtime_generation").unwrap(), 1);
            assert_eq!(
                receipt.get_i64("turn_sequence").unwrap() as u64,
                old_agent.conversation.active_turn.unwrap(),
            );
            let key = layer2_core::operation_keys::DeterministicKeyTree::new(
                id.as_str(),
                admitted.get_str("_id").unwrap(),
                fence as u64,
            )
            .supervisor_operation_key("cancel_turn");
            assert_eq!(receipt.get_str("op_key").unwrap(), key.as_str());
            assert_eq!(
                receipt.get_str("deadline").unwrap(),
                admitted.get_str("queue_deadline").unwrap()
            );
        }
    } else {
        if stale && matches!(kind, Kind::Edit) {
            assert!(
                matches!(
                    result,
                    Ok(Outcome::QueuedInput(QueuedInputOutcome::StaleObservation))
                ),
                "stale queued edit must retain its typed refusal"
            );
        } else {
            assert!(
                result.is_err(),
                "uncertain/stale/exhausted leaf must not publish"
            );
        }
        assert_eq!(after, before);
        if unknown {
            assert_eq!((hits, attempts), (1, 1));
        } else if stale {
            assert_eq!((hits, attempts), (1, 2));
        } else {
            assert!(attempts > 1 && attempts < 200);
            assert_eq!(hits, attempts);
            assert!(elapsed < Duration::from_secs(8));
        }
    }
    // Public admission does not acquire or advance a runtime owner. Its own
    // Agent fence still runs exactly once per reached admission attempt.
    assert!(!commands.iter().any(|command| matches!(
        command.get_str("update").ok(),
        Some("cma_agent_manager_members" | "cma_agent_owners")
    )));
    let fences = commands
        .iter()
        .filter(|command| {
            command.get_str("update").ok() == Some("agents")
                && command.get_array("updates").is_ok_and(|updates| {
                    updates.iter().any(|update| {
                        update
                            .as_document()
                            .and_then(|row| row.get_document("u").ok())
                            .and_then(|change| change.get_document("$inc").ok())
                            .is_some_and(|fields| {
                                fields.contains_key("agent_command_admission_fence")
                            })
                    })
                })
        })
        .count();
    let successful_extra_fences = if failures == 1 && !unknown && !stale {
        // A composed pair admits both commands in the successful transaction.
        request.added_commands() - 1
    } else {
        0
    };
    assert_eq!(
        fences,
        if stale {
            1
        } else {
            attempts + successful_extra_fences
        }
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn ordinary_admission_retries_leaf_abort_after_successful_root_fence() {
    exercise(Kind::Ordinary, 1, &["TransientTransactionError"], false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn targeted_interrupt_settlement_requires_the_persisted_cutoff() {
    scenarios::targeted_interrupt_settlement_requires_the_persisted_cutoff(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn targeted_interrupt_repairs_premature_success_only_with_the_cutoff() {
    scenarios::targeted_interrupt_settlement_requires_the_persisted_cutoff(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn targeted_interrupt_parks_when_its_target_is_lost() {
    pair::exercise_lost_interrupt_target().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn targeted_interrupt_refuses_invalid_cancel_authority() {
    pair::exercise_invalid_cancel_authority().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn targeted_interrupt_retains_delivery_failure_after_turn_ends() {
    use layer2_core::sandbox::AgentOperationDelivery;
    for (delivery, expected) in [
        (
            AgentOperationDelivery::PreWriteFailed,
            CommandFailureCode::RuntimeUnavailable,
        ),
        (
            AgentOperationDelivery::RuntimeLost,
            CommandFailureCode::RuntimeLost,
        ),
    ] {
        let f = Fixture::new().await;
        let (prior, control) = pair::dispatch_targeted_interrupt(&f.store).await;
        pair::finish_naturally(&f.store, &prior, false, Some(delivery)).await;
        let id = &control.binding.command_id;
        let applied = f.store.reconcile_command(id).await.unwrap();
        assert_eq!(applied.status, AgentResponseStatus::Failed);
        assert_eq!(applied.work.failure.as_ref().unwrap().code, expected);
        assert_eq!(f.store.reconcile_command(id).await.unwrap(), applied);
        assert_eq!(
            f.store.get_command_for_read(id).await.unwrap(),
            Some((applied, false))
        );
        f.cleanup().await;
    }
}

async fn assert_completed_cutoff_reads(store: &MongoSandboxStore, control: &AdmittedAgentCommand) {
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
async fn pause_turn_settlement_preserves_the_other_command() {
    scenarios::pause_turn_settlement_preserves_the_other_command().await;
}

async fn composed_pair_targeted_and_queue_admissions_retry_leaf_abort_case(kind: Kind) {
    exercise(kind, 1, &["TransientTransactionError"], false).await;
}
async fn leaf_unknown_and_both_labels_never_replay_or_publish_case(
    kind: Kind,
    labels: Vec<&'static str>,
) {
    exercise(kind, 1, &labels, false).await;
}
async fn leaf_retry_refuses_durable_takeover_with_live_local_token_case(kind: Kind) {
    exercise(kind, 1, &["TransientTransactionError"], true).await;
}
async fn leaf_retry_exhaustion_is_bounded_without_partial_admission_case(kind: Kind) {
    exercise(kind, usize::MAX, &["TransientTransactionError"], false).await;
}

async fn snapshot(store: &MongoSandboxStore) -> Vec<Vec<Document>> {
    let mut rows = Vec::new();
    for collection in [
        &store.agents,
        &store.sandboxes,
        &store.agent_commands,
        &store.agent_command_orders,
        &store.command_authorization_audits,
    ] {
        rows.push(
            collection
                .find(doc! {})
                .sort(doc! {"_id": 1})
                .await
                .unwrap()
                .try_collect()
                .await
                .unwrap(),
        );
    }
    rows
}

#[path = "typed_fence_cases.rs"]
mod cases;

async fn persist_predecessor_success(
    store: &MongoSandboxStore,
    id: &layer2_core::ids::AgentCommandId,
) {
    let filter = doc! {"_id": id.as_str()};
    let original = store
        .agent_commands
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    // The historical reconciliation path reproduces the predecessor's write
    // from actual transport delivery evidence, without a cutoff event.
    store
        .agent_commands
        .update_one(filter.clone(), doc! {"$unset": {"turn_cancel": ""}})
        .await
        .unwrap();
    let premature = store.reconcile_command(id).await.unwrap();
    assert_eq!(premature.status, AgentResponseStatus::Completed);
    assert_eq!(
        store.get_command(id).await.unwrap(),
        Some(premature.clone())
    );
    store
        .agent_commands
        .update_one(
            filter.clone(),
            doc! {"$set": {"turn_cancel": original.get("turn_cancel").unwrap()}},
        )
        .await
        .unwrap();
    for _ in 0..2 {
        assert_eq!(
            store.get_command(id).await,
            Err(CommandLedgerError::Corrupt)
        );
        assert_eq!(
            store.get_command_for_read(id).await,
            Err(CommandLedgerError::Corrupt)
        );
        assert_eq!(
            store.reconcile_command(id).await,
            Err(CommandLedgerError::Corrupt)
        );
        assert_eq!(
            store
                .read_control_receipt(&premature.scope(), &premature.key_sha256)
                .await,
            Err(CommandLedgerError::Corrupt)
        );
    }
    assert!(!store
        .agent_commands
        .find_one(filter)
        .await
        .unwrap()
        .unwrap()
        .contains_key("turn_cancel_outcome"));
}
