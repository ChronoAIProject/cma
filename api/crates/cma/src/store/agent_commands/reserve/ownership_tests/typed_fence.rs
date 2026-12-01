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
    use crate::store::agent_commands::targeted_control::TurnInterruptPublication;
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use cma_am_mongo_primitives::guarded::{
        preempt_with_fence, transition_with_fence, PreemptionOutcome, TransitionOutcome,
    };
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

    let f = Fixture::new().await;
    let (agent_id, Request::Targeted(intent)) = Request::prepare(&f.store, Kind::Targeted).await
    else {
        unreachable!();
    };
    let control = f.store.reserve_targeted_control(*intent).await.unwrap();
    let prior = f.store.get_agent(&agent_id).await.unwrap().unwrap();
    let entry = layer2_core::sandbox::AgentLogEntry {
        agent_id: agent_id.clone(),
        seq: prior.conversation.last_seq + 1,
        appended_at: layer2_core::now_rfc3339(),
        kind: layer2_core::sandbox::AgentLogKind::TurnInterrupted {
            turn_sequence: control.binding.turn_sequence,
        },
    };
    let lease = ActiveOpLease::successor(
        None,
        "original-turn".into(),
        MajorOpKind::Turn,
        "member".into(),
        10,
    )
    .unwrap();
    let mut tx = f.store.client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    assert_eq!(
        preempt_with_fence(
            &f.store.agents,
            &mut tx,
            agent_id.as_str(),
            mongodb::bson::serialize_to_document(&lease).unwrap(),
            doc! {},
        )
        .await
        .unwrap(),
        PreemptionOutcome::Applied {
            fence: lease.op_fence
        },
    );
    let mut next = prior.clone();
    next.transition(
        layer2_core::sandbox::AgentStatus::Ready,
        entry.appended_at.clone(),
        None,
    )
    .unwrap();
    next.conversation.last_seq = entry.seq;
    next.conversation.active_turn = None;
    next.conversation.operation = None;
    let document = crate::store::agents::agent_document(&next).unwrap();
    assert_eq!(
        transition_with_fence(
            &f.store.agents,
            &mut tx,
            agent_id.as_str(),
            lease.op_fence,
            "working",
            doc! {"$set": {"status": "ready", "last_seq": entry.seq as i64,
            "revision": next.revision as i64, "record": document.get_document("record").unwrap()}},
        )
        .await
        .unwrap(),
        TransitionOutcome::Applied,
    );
    let publication = || TurnInterruptPublication {
        previous_agent: &prior,
        agent_fence: lease.op_fence,
        control_id: &control.binding.command_id,
        cutoff: &entry,
    };
    assert!(matches!(
        f.store
            .settle_targeted_interrupt(&mut tx, publication())
            .await,
        Err(crate::store::agent_commands::ApplyError::Domain(
            CommandLedgerError::Conflict
        )),
    ));
    f.store
        .agent_log
        .insert_one(crate::store::agent_log::log_document(&entry).unwrap())
        .session(&mut tx)
        .await
        .unwrap();
    let budget_key = crate::store::budget::turn_key(&prior, control.binding.turn_sequence);
    let generation = i64::try_from(prior.conversation.runtime_generation.unwrap()).unwrap();
    let wrong_budget = doc! {
        "_id": &budget_key,
        "document_schema_version": crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION,
        "record": {
            "owner": prior.owner.as_str(), "agent_id": agent_id.as_str(),
            "turn_sequence": i64::try_from(control.binding.turn_sequence).unwrap(),
            "runtime_generation": generation + 1,
            "reservation": {"settled": false},
        },
    };
    f.store
        .model_budget
        .insert_one(wrong_budget.clone())
        .session(&mut tx)
        .await
        .unwrap();
    let source_filter = doc! {"_id": control.binding.response_command_id.as_str()};
    let lane_filter = doc! {"_id": agent_id.as_str()};
    let original_command = f
        .store
        .agent_commands
        .find_one(source_filter.clone())
        .session(&mut tx)
        .await
        .unwrap();
    let original_lane = f
        .store
        .agent_command_orders
        .find_one(lane_filter.clone())
        .session(&mut tx)
        .await
        .unwrap();
    assert!(matches!(
        f.store
            .settle_targeted_interrupt(&mut tx, publication())
            .await,
        Err(crate::store::agent_commands::ApplyError::Domain(
            CommandLedgerError::StaleClaim
        )),
    ));
    assert_eq!(
        f.store
            .agent_commands
            .find_one(source_filter)
            .session(&mut tx)
            .await
            .unwrap(),
        original_command
    );
    assert_eq!(
        f.store
            .agent_command_orders
            .find_one(lane_filter)
            .session(&mut tx)
            .await
            .unwrap(),
        original_lane
    );
    let budget_filter = doc! {"_id": &budget_key};
    assert_eq!(
        f.store
            .model_budget
            .find_one(budget_filter.clone())
            .session(&mut tx)
            .await
            .unwrap(),
        Some(wrong_budget)
    );
    f.store
        .model_budget
        .delete_one(budget_filter)
        .session(&mut tx)
        .await
        .unwrap();
    for _ in 0..2 {
        f.store
            .settle_targeted_interrupt(&mut tx, publication())
            .await
            .unwrap();
    }
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    let source = f
        .store
        .get_command(&control.binding.response_command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(source.status, AgentResponseStatus::Cancelled);
    let control = f
        .store
        .get_command(&control.binding.command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(control.status, AgentResponseStatus::Completed);
    let ready = f.store.get_agent(&agent_id).await.unwrap().unwrap();
    assert_eq!(
        ready.conversation.conversation_id,
        prior.conversation.conversation_id
    );
    assert!(ready.conversation.active_turn.is_none());
    f.cleanup().await;
}
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn pause_turn_settlement_preserves_the_other_command() {
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use cma_am_mongo_primitives::guarded::{preempt_with_fence, PreemptionOutcome};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, AgentStatus};

    let f = Fixture::new().await;
    let (agent_id, Request::Targeted(intent)) = Request::prepare(&f.store, Kind::Targeted).await
    else {
        unreachable!();
    };
    let control = f.store.reserve_targeted_control(*intent).await.unwrap();
    let other = f
        .store
        .get_command(&control.binding.command_id)
        .await
        .unwrap()
        .unwrap();
    let previous = f.store.get_agent(&agent_id).await.unwrap().unwrap();
    let cutoff = AgentLogEntry {
        agent_id: agent_id.clone(),
        seq: previous.conversation.last_seq + 1,
        appended_at: layer2_core::now_rfc3339(),
        kind: AgentLogKind::TurnInterrupted {
            turn_sequence: control.binding.turn_sequence,
        },
    };
    let pause = ActiveOpLease::successor(
        None,
        "pause-contract".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        10,
    )
    .unwrap();
    let mut paused = previous.clone();
    paused
        .transition(AgentStatus::Paused, cutoff.appended_at.clone(), None)
        .unwrap();
    paused.conversation.active_turn = None;
    paused.conversation.operation = None;
    paused.conversation.last_seq = cutoff.seq;
    let mut fields = crate::store::agents::agent_replacement_fields(&paused).unwrap();
    fields.insert("last_seq", i64::try_from(cutoff.seq).unwrap());
    let lease = mongodb::bson::serialize_to_document(&pause).unwrap();
    let mut tx = f.store.client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    for (collection, id, mutation) in [
        (
            &f.store.sandboxes,
            previous.sandbox_id.as_str(),
            doc! {"$set": {"status": "pausing"}},
        ),
        (&f.store.agents, agent_id.as_str(), doc! {"$set": fields}),
    ] {
        assert_eq!(
            preempt_with_fence(collection, &mut tx, id, lease.clone(), mutation)
                .await
                .unwrap(),
            PreemptionOutcome::Applied {
                fence: pause.op_fence
            },
        );
    }
    assert!(matches!(
        f.store
            .settle_pause_turn(&mut tx, &pause, &previous, pause.op_fence, &cutoff)
            .await,
        Err(crate::store::agent_commands::ApplyError::Domain(
            CommandLedgerError::Conflict
        )),
    ));
    f.store
        .agent_log
        .insert_one(crate::store::agent_log::log_document(&cutoff).unwrap())
        .session(&mut tx)
        .await
        .unwrap();
    let mut wrong_generation = previous.clone();
    wrong_generation.conversation.runtime_generation = previous
        .conversation
        .runtime_generation
        .map(|generation| generation + 1);
    assert!(matches!(
        f.store
            .settle_pause_turn(&mut tx, &pause, &wrong_generation, pause.op_fence, &cutoff)
            .await,
        Err(crate::store::agent_commands::ApplyError::Domain(
            CommandLedgerError::StaleClaim
        )),
    ));
    for _ in 0..2 {
        f.store
            .settle_pause_turn(&mut tx, &pause, &previous, pause.op_fence, &cutoff)
            .await
            .unwrap();
    }
    assert!(matches!(
        commit_transaction(&mut tx).await,
        CommitOutcome::Committed
    ));
    let source = f
        .store
        .get_command(&control.binding.response_command_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(source.status, AgentResponseStatus::Cancelled);
    assert_eq!(
        f.store
            .get_command(&control.binding.command_id)
            .await
            .unwrap(),
        Some(other)
    );
    f.cleanup().await;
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
