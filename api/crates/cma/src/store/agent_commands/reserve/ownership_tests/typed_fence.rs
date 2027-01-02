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
use mongodb::bson::{doc, Bson, Document};
use std::time::Duration;
#[path = "typed_fence/fixture.rs"]
mod fixture;
#[path = "typed_fence/late_stop.rs"]
mod late_stop;
#[path = "typed_fence/pair.rs"]
mod pair;
#[path = "typed_fence/scenarios.rs"]
mod scenarios;
use fixture::Fixture;
use pair::assert_attempts;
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
        .filter(|event| matches!(event.command.get_bool("startTransaction"), Ok(true)))
        .count();
    assert_attempts(commands.iter().map(|event| &event.command), attempts);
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
        let admission_fence = |rows: &[Document]| {
            let row = rows
                .iter()
                .find(|row| row.get_str("_id").ok() == Some(id.as_str()))
                .unwrap();
            match row.get("agent_command_admission_fence") {
                None => 0,
                Some(Bson::Int32(value)) => i64::from(*value),
                Some(Bson::Int64(value)) => *value,
                Some(other) => panic!("unexpected admission fence: {other:?}"),
            }
        };
        assert_eq!(
            admission_fence(&after[0]) - admission_fence(&before[0]),
            i64::try_from(request.added_commands()).unwrap(),
        );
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
    assert!(!commands.iter().any(|event| matches!(
        event.command.get_str("update").ok(),
        Some("cma_agent_manager_members" | "cma_agent_owners")
    )));
    let namespace = format!("{}.agents", f.name);
    let fences: usize = commands
        .iter()
        .filter_map(|event| {
            let (_, increment) =
                admission_fence_command(&event.command, &event.db, &f.name, &namespace)?;
            // An injected command failure reaches one wire fence and applies no increment.
            // The successful composed reservation can advance two admissions in one write.
            let failed = observed.iter().any(|failure| failure.0 == event.request_id);
            Some(if failed { 1 } else { increment })
        })
        .sum();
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

async fn assert_settlement_replay_requires_interrupted_source<'a>(
    store: &MongoSandboxStore,
    tx: &mut mongodb::ClientSession,
    publication: impl Fn()
        -> crate::store::agent_commands::targeted_control::TurnInterruptPublication<'a>,
    source_filter: Document,
) {
    use crate::store::agent_commands::ApplyError;

    let source = store
        .agent_commands
        .find_one(source_filter.clone())
        .session(&mut *tx)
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
        .session(&mut *tx)
        .await
        .unwrap();
    let result = store.settle_targeted_interrupt(tx, publication()).await;
    assert!(
        matches!(result, Err(ApplyError::Domain(CommandLedgerError::Corrupt))),
        "{result:?}"
    );
    store
        .agent_commands
        .replace_one(source_filter, source)
        .session(&mut *tx)
        .await
        .unwrap();
    store
        .settle_targeted_interrupt(tx, publication())
        .await
        .unwrap();
}

async fn seed_predecessor_park(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    reason: &str,
) -> Document {
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;

    let marker = doc! {
        "version": 1_i32,
        "id": "10000000-0000-4000-8000-000000000000",
        "parked": true,
        "reason": reason,
        "retry_after": mongodb::bson::Bson::Null,
        "command_revision": i64::try_from(command.revision).unwrap(),
        "operation_sequence": i64::try_from(command.work.dispatch.as_ref().unwrap().operation_sequence).unwrap(),
    };
    let updated = store
        .agent_commands
        .update_one(
            doc! {"_id": command.receipt.envelope.command_id.as_str()},
            doc! {"$set": {FIELD: &marker}},
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    marker
}

async fn discovered(store: &MongoSandboxStore, command: &AdmittedAgentCommand) -> bool {
    store
        .command_work_page(&PageRequest::new(20, None).unwrap())
        .await
        .unwrap()
        .items
        .iter()
        .any(|candidate| {
            candidate.receipt.envelope.command_id == command.receipt.envelope.command_id
        })
}

async fn retry_after_missing_lane(store: &MongoSandboxStore, command: &AdmittedAgentCommand) {
    use cma_core_store::agent_commands::command_review::RECONCILIATION_MARKER as FIELD;

    let id = &command.receipt.envelope.command_id;
    let lane = store
        .agent_command_orders
        .find_one_and_delete(doc! {
            "_id": command.receipt.envelope.agent_id.as_str()
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(store.reconcile_command(id).await.unwrap(), *command);
    assert!(!discovered(store, command).await);
    store.agent_command_orders.insert_one(lane).await.unwrap();
    let previous = store.agent_commands.find_one_and_update(
        doc! {"_id": id.as_str()},
        doc! {"$set": {format!("{FIELD}.retry_after"): mongodb::bson::DateTime::from_millis(0)}},
    ).await.unwrap().unwrap();
    let marker = previous.get_document(FIELD).unwrap();
    assert_eq!(marker.get_str("reason").unwrap(), "missing_lane");
    assert!(!marker.get_bool("parked").unwrap());
    assert!(discovered(store, command).await);
}

fn admission_fence_command(
    command: &Document,
    database: &str,
    fixture_database: &str,
    agent_namespace: &str,
) -> Option<(&'static str, usize)> {
    let fence_increment = |operation: &Document, field| {
        let change = operation.get_document(field).ok()?;
        let increment = change
            .get_document("$inc")
            .ok()?
            .get("agent_command_admission_fence")?;
        let units = match increment {
            Bson::Int32(units) => i64::from(*units),
            Bson::Int64(units) => *units,
            _ => return None,
        };
        usize::try_from(units).ok().filter(|&units| units > 0)
    };
    if database == fixture_database && command.get_str("update").ok() == Some("agents") {
        let units: usize = command
            .get_array("updates")
            .ok()?
            .iter()
            .filter_map(|operation| operation.as_document())
            .filter_map(|operation| fence_increment(operation, "u"))
            .sum();
        return (units > 0).then_some(("update", units));
    }
    if !command.contains_key("bulkWrite") || command.get_bool("ordered").ok() != Some(true) {
        return None;
    }
    let namespaces = command.get_array("nsInfo").ok()?;
    let units: usize = command
        .get_array("ops")
        .ok()?
        .iter()
        .filter_map(|operation| operation.as_document())
        .filter_map(|operation| {
            let index = usize::try_from(operation.get_i32("update").ok()?).ok()?;
            let namespace = namespaces.get(index)?.as_document()?.get_str("ns").ok()?;
            Some((operation, namespace))
        })
        .filter(|(_, namespace)| *namespace == agent_namespace)
        .filter_map(|(operation, _)| fence_increment(operation, "updateMods"))
        .sum();
    (units > 0).then_some(("bulkWrite", units))
}

#[test]
fn fault_target_requires_the_fixture_agents_namespace_and_admission_increment() {
    let increment = doc! {"$inc": {"agent_command_admission_fence": 1}};
    let legacy = doc! {"update": "agents", "updates": [{"u": increment.clone()}]};
    let ordered = doc! {
        "bulkWrite": 1,
        "ordered": true,
        "nsInfo": [{"ns": "fixture.agents"}, {"ns": "other.agents"}],
        "ops": [{"update": 0, "updateMods": increment.clone()}],
    };
    let target = |command: &Document, db: &str| {
        admission_fence_command(command, db, "fixture", "fixture.agents")
    };
    assert_eq!(target(&legacy, "fixture"), Some(("update", 1)));
    assert_eq!(target(&legacy, "other"), None);
    assert_eq!(target(&ordered, "admin"), Some(("bulkWrite", 1)));

    let mut paired = ordered.clone();
    paired.insert(
        "ops",
        vec![doc! {"update": 0, "updateMods": {"$inc": {"agent_command_admission_fence": 2_i64}}}],
    );
    assert_eq!(target(&paired, "admin"), Some(("bulkWrite", 2)));

    let mut unrelated = ordered;
    unrelated.insert("ops", vec![doc! {"update": 1, "updateMods": increment}]);
    assert_eq!(target(&unrelated, "admin"), None);
    unrelated.insert(
        "ops",
        vec![doc! {"update": 0, "updateMods": {"$inc": {"revision": 1}}}],
    );
    assert_eq!(target(&unrelated, "admin"), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn claimed_control_requires_the_original_message_and_owner() {
    let f = Fixture::new().await;
    let (_, admitted) = pair::acknowledge_targeted_interrupt(&f.store).await;
    let binding = &admitted.binding;
    let control = f.store.get_command(&binding.command_id).await.unwrap().unwrap();
    let source = f.store.get_command(&binding.response_command_id).await.unwrap().unwrap();
    assert_eq!(binding.validate_claimed_response(&control, &source), Ok(()));
    assert_eq!(binding.validate_response(&control, &source), Ok(()));

    let mut wrong_owner = source.clone();
    wrong_owner.receipt.envelope.owner = match &source.receipt.envelope.owner {
        AgentOwner::Person { subject } => AgentOwner::Organization { subject: subject.clone() },
        AgentOwner::Organization { subject } => AgentOwner::Person { subject: subject.clone() },
    };
    assert_eq!(binding.validate_claimed_response(&control, &wrong_owner), Err(CommandLedgerError::Corrupt));
    let mut wrong_agent = source.clone();
    wrong_agent.receipt.envelope.agent_id = AgentId("different-agent".into());
    assert_eq!(binding.validate_claimed_response(&control, &wrong_agent), Err(CommandLedgerError::Corrupt));
    let mut wrong_turn = source.clone();
    wrong_turn.work.dispatch.as_mut().unwrap().turn_sequence += 1;
    assert_eq!(binding.validate_claimed_response(&control, &wrong_turn), Err(CommandLedgerError::Corrupt));
    let mut missing_dispatch = source.clone();
    missing_dispatch.work.dispatch = None;
    assert_eq!(binding.validate_claimed_response(&control, &missing_dispatch), Err(CommandLedgerError::Corrupt));
    let mut other_command = binding.clone();
    other_command.response_command_id = layer2_core::ids::AgentCommandId::generate();
    assert_eq!(other_command.validate_claimed_response(&control, &source), Err(CommandLedgerError::Corrupt));
    let mut other_response = binding.clone();
    other_response.response_id = layer2_core::ids::AgentResponseId::generate();
    assert_eq!(other_response.validate_claimed_response(&control, &source), Err(CommandLedgerError::Corrupt));
    let mut wrong_message = source.clone();
    wrong_message.receipt.envelope.command = AgentCommand::Interrupt;
    assert_eq!(binding.validate_claimed_response(&control, &wrong_message), Err(CommandLedgerError::Corrupt));
    let mut invalid = binding.clone();
    invalid.schema_version += 1;
    assert_eq!(invalid.validate_claimed_response(&control, &source), Err(CommandLedgerError::Corrupt));
    assert_eq!(f.store.get_command(&binding.command_id).await.unwrap(), Some(control));
    assert_eq!(f.store.get_command(&binding.response_command_id).await.unwrap(), Some(source));
    f.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable failpoint Mongo"]
async fn inline_interrupt_keeps_the_selected_row_and_proposed_claim() {
    use crate::store::agent_commands::{worker_apply, ApplyError};
    use crate::store::sandbox_mongo::start_transaction;

    let f = Fixture::new().await;
    let (id, Request::Targeted(mut intent)) = Request::prepare(&f.store, Kind::Targeted).await else {
        unreachable!();
    };
    let current = f.store.get_agent(&id).await.unwrap().unwrap();
    let agent = pair::confirm_operation_write(&f.store, current).await;
    intent.command.expected_agent_revision = agent.revision;
    intent.observed_agent_revision = agent.revision;
    let admitted = f.store.reserve_targeted_control(*intent).await.unwrap();
    let observed = admitted.record;
    let mut tx = f.store.client.start_session().await.unwrap();
    start_transaction(&mut tx).await.unwrap();
    let (lane, ordered) = f.store.core().read_interrupt_claim_queue_in_session(&id, &mut tx).await.unwrap();
    let now = layer2_core::now_rfc3339();
    let (selected, row) = worker_apply::select_ready(ordered, Some(&agent), &now).unwrap();
    assert_eq!(selected, observed);
    let proposed = CommandClaim {
        agent_id: id.clone(),
        command_id: observed.receipt.envelope.command_id.clone(),
        holder: "inline-worker".into(),
        fence: lane.next_fence,
    };
    let (claimed, updated, retained) = worker_apply::claim_interrupt(
        &f.store, &agent, &proposed, &observed, &mut tx,
    ).await.unwrap();
    assert_eq!(retained, row);
    let mut reference_command = selected.clone();
    let mut reference_lane = lane.clone();
    let request = CommandClaimRequest {
        agent_id: id.clone(),
        holder: proposed.holder.clone(),
        now: now.clone(),
        expires_at: observed.queue_deadline.clone(),
    };
    assert!(reference_lane.claim(&mut reference_command, &request).unwrap());
    assert_eq!(claimed, reference_command);
    assert_eq!(updated, reference_lane);
    assert_eq!(claimed.revision, observed.revision + 1);
    assert_eq!(updated.next_fence, lane.next_fence + 1);
    assert_eq!(updated.lease, claimed.work.lease);
    let lease = claimed.work.lease.as_ref().unwrap();
    assert_eq!(lease.claim, proposed);
    assert_eq!(lease.expires_at, observed.queue_deadline);
    assert!(claimed.work.dispatch.is_none());

    let attempt = |proposal: &CommandClaim, candidate: &AdmittedAgentCommand, clock: &str| {
        worker_apply::claim_selected_interrupt(
            &agent, proposal, &observed, candidate.clone(), lane.clone(), row.clone(), clock,
        )
    };
    let mut other = selected.clone();
    other.receipt.envelope.command_id = layer2_core::ids::AgentCommandId::generate();
    let mut wrong_fence = proposed.clone();
    wrong_fence.fence += 1;
    let mut wrong_command = proposed.clone();
    wrong_command.command_id = other.receipt.envelope.command_id.clone();
    for refusal in [
        attempt(&proposed, &other, &now),
        attempt(&proposed, &selected, &observed.queue_deadline),
        attempt(&wrong_fence, &selected, &now),
        attempt(&wrong_command, &selected, &now),
    ] {
        assert!(matches!(refusal, Err(ApplyError::Domain(CommandLedgerError::StaleClaim))));
    }
    let mut invalid = proposed.clone();
    invalid.holder.clear();
    assert!(matches!(attempt(&invalid, &selected, &now), Err(ApplyError::Domain(CommandLedgerError::Invalid))));
    tx.abort_transaction().await.unwrap();
    assert_eq!(f.store.get_command(&proposed.command_id).await.unwrap(), Some(observed));
    let mut check = f.store.client.start_session().await.unwrap();
    start_transaction(&mut check).await.unwrap();
    let (untouched, _) = f.store.core().read_interrupt_claim_queue_in_session(&id, &mut check).await.unwrap();
    assert_eq!(untouched, lane);
    check.abort_transaction().await.unwrap();
    f.cleanup().await;
}
