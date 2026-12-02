use super::*;

#[test]
fn idle_reopen_receipt_keeps_the_original_fence_after_takeover() {
    use crate::store::sandbox_maintenance::mongo_integration_tests::active_sandbox;
    use layer2_core::sandbox::{RetainedReopenProof, TypedFailure};

    let mut parent = active_sandbox("sbx_idle_reopen_fixture");
    parent.revision = 2;
    let key = "a".repeat(64);
    let lease = ActiveOpLease::successor(
        None,
        operation_id(&parent, 1, &key, 1),
        MajorOpKind::ReviveSandbox,
        "fixture-member".into(),
        1_000,
    )
    .unwrap();
    let takeover = lease.take_over("fixture-successor".into(), 7_000).unwrap();
    let mut receipt = RetainedReopenReceipt {
        version: 1,
        owner: parent.owner.clone(),
        sandbox_id: parent.id.clone(),
        expected_revision: 1,
        key_sha256: key,
        snapshot_sha256: "b".repeat(64),
        result_sha256: "c".repeat(64),
        original_failure: TypedFailure {
            class: "runtime_lost".into(),
            detail: "fixture".into(),
        },
        proof: RetainedReopenProof {
            expected_runtime: parent.runtime.clone().unwrap(),
            observed_boot: "d".repeat(32),
            home_identity: "e".repeat(64),
            provider_plan: serde_json::Value::Null,
            provider_plan_sha256: "f".repeat(64),
            histories: Vec::new(),
        },
        accepted: RetainedReopenAccepted {
            operation_id: lease.op_id,
            revision: 2,
            accepted_at: "2026-09-05T00:30:00Z".into(),
        },
    };
    assert!(validate_receipt(&receipt, &parent, None).is_err());
    parent.hydrate_operation_lease(Some(takeover.clone()));
    validate_receipt(&receipt, &parent, None).unwrap();
    let admitted = receipt.accepted.operation_id.clone();
    parent.lifecycle.next_authority = 8;
    let canonical_legacy = format!("sandbox-lifecycle-v1:{}:7", parent.id);
    for damaged in [
        String::new(),
        "sandbox-lifecycle-v1:another-sandbox:7".into(),
        admitted.strip_prefix(OPERATION_PREFIX).unwrap().into(),
        canonical_legacy.clone(),
    ] {
        receipt.accepted.operation_id = damaged;
        assert!(validate_receipt(&receipt, &parent, None).is_err());
    }
    receipt.accepted.operation_id =
        operation_id(&parent, 1, &receipt.key_sha256, takeover.op_fence);
    assert!(validate_receipt(&receipt, &parent, None).is_err());

    // A later lease can leave an earlier numbered receipt in event history.
    let next = ActiveOpLease::successor(
        Some(&takeover),
        "fixture-later-operation".into(),
        MajorOpKind::PauseSandbox,
        "fixture-successor".into(),
        20_000,
    )
    .unwrap();
    parent.revision = 4;
    parent.hydrate_operation_lease(Some(next));
    receipt.accepted.operation_id = admitted.clone();
    validate_receipt(&receipt, &parent, None).unwrap();
    validate_receipt(&receipt, &parent, Some(1)).unwrap();
    assert!(validate_receipt(&receipt, &parent, Some(2)).is_err());
    receipt.accepted.operation_id = canonical_legacy.clone();
    assert!(validate_receipt(&receipt, &parent, Some(1)).is_err());
    receipt.accepted.operation_id = admitted.strip_prefix(OPERATION_PREFIX).unwrap().into();
    assert!(validate_receipt(&receipt, &parent, None).is_err());

    parent.hydrate_operation_lease(None);
    receipt.accepted.operation_id = canonical_legacy;
    validate_receipt(&receipt, &parent, None).unwrap();
    parent.lifecycle.next_authority = 7;
    assert!(validate_receipt(&receipt, &parent, None).is_err());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn idle_reopen_replays_only_the_original_admission_after_a_successor() {
    use crate::store::{
        retained_reopen::mongo_fixtures::{legacy_request, reopen_fixture},
        sandbox_maintenance::mongo_integration_tests::database,
    };
    use layer2_core::sandbox::store::SandboxStore;

    const EVENT_RECEIPT: &str = "retained_reopen_receipt";

    let (client, name, store) = database().await;
    let mut request = reopen_fixture(&store, "sbx_idle_reopen_admission_fence").await;
    request.proof.observed_boot = "d".repeat(32);
    let id = request.snapshot.retained.sandbox.id.clone();
    let sandbox_key = doc! {"_id": id.as_str()};
    let first_key = request.key_sha256.clone();
    let first = store.admit_retained_reopen(request).await.unwrap();
    let mut repeats = Vec::new();
    for (key, boot) in [
        ("f".repeat(64), "e".repeat(32)),
        ("a".repeat(64), "f".repeat(32)),
    ] {
        fail_idle_reopen(&store, &id).await;
        let snapshot = store.retained_reopen_snapshot(&id).await.unwrap();
        let mut request = legacy_request(snapshot, key.clone());
        request.proof.observed_boot = boot;
        request.repeat_authorized = true;
        let accepted = store.admit_retained_reopen(request).await.unwrap();
        repeats.push((key, accepted));
    }
    settle_pause_successor(&store, &id).await;

    let legacy_id = |generation| format!("sandbox-lifecycle-v1:{id}:{generation}");
    let numbered_original = store
        .sandboxes
        .find_one(sandbox_key.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(admitted_fence(&numbered_original).unwrap().is_some());
    assert_eq!(
        store
            .retained_reopen_receipt(&id)
            .await
            .unwrap()
            .unwrap()
            .accepted,
        first
    );
    let mut original = numbered_original.clone();
    replace_receipt_operation(&mut original, FIELD, legacy_id(5));
    store
        .sandboxes
        .replace_one(sandbox_key.clone(), original.clone())
        .await
        .unwrap();
    assert!(matches!(
        store.retained_reopen_receipt(&id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(matches!(
        store.retained_reopen_history(&id, Some(&first_key)).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    store
        .sandboxes
        .replace_one(sandbox_key.clone(), numbered_original)
        .await
        .unwrap();
    original.remove(ADMITTED_FENCE_FIELD);

    for (index, (key, accepted)) in repeats.iter().enumerate() {
        let history = store.retained_reopen_history(&id, Some(key)).await.unwrap();
        assert_eq!(&history.replay.unwrap().accepted, accepted);
        let event_filter =
            doc! {"sandbox_id": id.as_str(), "retained_reopen_receipt.key_sha256": key};
        let numbered = store
            .sandbox_events
            .find_one(event_filter.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(
            admitted_fence(numbered.get_document(EVENT_RECEIPT).unwrap())
                .unwrap()
                .is_some()
        );
        let mut legacy = numbered.clone();
        replace_receipt_operation(&mut legacy, EVENT_RECEIPT, legacy_id(6 + index));
        store
            .sandbox_events
            .replace_one(event_filter.clone(), legacy.clone())
            .await
            .unwrap();
        assert!(matches!(
            store.retained_reopen_history(&id, Some(key)).await,
            Err(SandboxStoreError::Corrupt(_))
        ));
        store
            .sandbox_events
            .replace_one(event_filter, numbered)
            .await
            .unwrap();
    }

    // The original remains historical when the numbered pointer belongs to a later repeat.
    store
        .sandboxes
        .replace_one(sandbox_key.clone(), original.clone())
        .await
        .unwrap();
    assert_eq!(
        store
            .retained_reopen_receipt(&id)
            .await
            .unwrap()
            .unwrap()
            .accepted
            .operation_id,
        legacy_id(5)
    );
    assert_eq!(
        store
            .retained_reopen_history(&id, Some(&first_key))
            .await
            .unwrap()
            .replay
            .unwrap()
            .accepted
            .operation_id,
        legacy_id(5)
    );

    // Pre-cutover receipts have neither a numbered fence nor the numbered event pointer.
    original.remove(EVENT_SEQ_FIELD);
    store
        .sandboxes
        .replace_one(sandbox_key, original)
        .await
        .unwrap();
    assert_eq!(
        store
            .retained_reopen_receipt(&id)
            .await
            .unwrap()
            .unwrap()
            .accepted
            .operation_id,
        legacy_id(5)
    );
    for (index, (key, _)) in repeats.iter().enumerate() {
        store
            .sandbox_events
            .update_one(
                doc! {"sandbox_id": id.as_str(), "retained_reopen_receipt.key_sha256": key},
                doc! {
                    "$set": {"retained_reopen_receipt.accepted.operation_id": legacy_id(6 + index)},
                    "$unset": {"retained_reopen_receipt.idle_reopen_admitted_fence": ""},
                },
            )
            .await
            .unwrap();
        let history = store.retained_reopen_history(&id, Some(key)).await.unwrap();
        assert_eq!(
            history.replay.unwrap().accepted.operation_id,
            legacy_id(6 + index)
        );
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn idle_reopen_qualifies_the_original_numbered_event_pointer_after_pause() {
    use crate::store::{
        retained_reopen::mongo_fixtures::reopen_fixture,
        sandbox_maintenance::mongo_integration_tests::database,
    };
    use layer2_core::sandbox::store::SandboxStore;

    let (client, name, store) = database().await;
    let mut request = reopen_fixture(&store, "sbx_idle_reopen_prior_format").await;
    request.proof.observed_boot = "d".repeat(32);
    let id = request.snapshot.retained.sandbox.id.clone();
    let key = request.key_sha256.clone();
    let first = store.admit_retained_reopen(request).await.unwrap();
    settle_pause_successor(&store, &id).await;
    let filter = doc! {"_id": id.as_str()};
    let mut original = store
        .sandboxes
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(original.remove(ADMITTED_FENCE_FIELD).is_some());
    assert!(original.get_i64(EVENT_SEQ_FIELD).unwrap() > 0);
    store
        .sandboxes
        .replace_one(filter.clone(), original.clone())
        .await
        .unwrap();
    assert_eq!(
        store
            .retained_reopen_receipt(&id)
            .await
            .unwrap()
            .unwrap()
            .accepted,
        first
    );
    let history = store
        .retained_reopen_history(&id, Some(&key))
        .await
        .unwrap();
    assert_eq!(history.replay.unwrap().accepted, first);
    assert_eq!(
        store
            .retained_reopen_replay(&id)
            .await
            .unwrap()
            .unwrap()
            .accepted,
        first
    );

    replace_receipt_operation(&mut original, FIELD, format!("sandbox-lifecycle-v1:{id}:7"));
    store.sandboxes.replace_one(filter, original).await.unwrap();
    assert!(matches!(
        store.retained_reopen_receipt(&id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(matches!(
        store.retained_reopen_history(&id, Some(&key)).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    assert!(matches!(
        store.retained_reopen_replay(&id).await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    client.database(&name).drop().await.unwrap();
}

async fn settle_pause_successor(store: &MongoSandboxStore, id: &layer2_core::SandboxId) {
    use layer2_core::sandbox::{lifecycle::OpExecPhase, store::SandboxStore};

    fail_idle_reopen(store, id).await;
    let mut parent = store.get_sandbox(id).await.unwrap().unwrap();
    let mut successor = ActiveOpLease::successor(
        parent.operation_lease(),
        "fixture-pause-successor".into(),
        MajorOpKind::PauseSandbox,
        "fixture-member".into(),
        20_000,
    )
    .unwrap();
    successor.phase = OpExecPhase::FencingRollback;
    parent.hydrate_operation_lease(Some(successor.clone()));
    parent.lifecycle.next_authority = 8;
    parent.revision += 1;
    let mut fields = sandbox_replacement_fields(&parent).unwrap();
    fields.insert("op_lease", record_bson(&successor).unwrap());
    store
        .sandboxes
        .update_one(doc! {"_id": id.as_str()}, doc! {"$set": fields})
        .await
        .unwrap();
    assert_eq!(store.get_sandbox(id).await.unwrap(), Some(parent));
}

async fn fail_idle_reopen(store: &MongoSandboxStore, id: &layer2_core::SandboxId) {
    use crate::store::{sandbox_events::append_in_transaction, sandbox_mongo::start_transaction};
    use layer2_core::sandbox::{
        lifecycle::OpExecPhase, store::SandboxStore, SandboxEventKind, SandboxReviveFailureClass,
    };

    let mut failed = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(failed.status, SandboxStatus::Reviving);
    let mut lease = failed.in_flight_operation().unwrap().clone();
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    // An idle reopen uses the already bound runtime, so failure keeps that binding.
    let failure = SandboxReviveFailureClass::RestoreFailed.typed_failure("fixture reopen failed");
    let at = failed.updated_at.clone();
    failed.lifecycle.home_recovery = None;
    failed.lifecycle.paused_notice = None;
    failed.work.settle(at.clone());
    failed
        .transition(SandboxStatus::Failed, at.clone(), Some(failure.clone()))
        .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    failed.hydrate_operation_lease(Some(lease.clone()));
    failed.validate().unwrap();

    let mut session = store.client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    let mut fields = sandbox_replacement_fields(&failed).unwrap();
    fields.insert("op_lease", record_bson(&lease).unwrap());
    let update = store
        .sandboxes
        .update_one(doc! {"_id": id.as_str()}, doc! {"$set": fields})
        .session(&mut session)
        .await
        .unwrap();
    assert_eq!(update.matched_count, 1);
    match append_in_transaction(
        store,
        &mut session,
        id,
        at,
        SandboxEventKind::Failed { failure },
    )
    .await
    {
        Ok(_) => session.commit_transaction().await.unwrap(),
        Err(crate::store::sandbox_events::TransactionEventError::Domain(error)) => {
            panic!("{error}")
        }
        Err(crate::store::sandbox_events::TransactionEventError::Driver(error)) => {
            panic!("{error}")
        }
    }
}

fn replace_receipt_operation(row: &mut Document, field: &str, operation_id: String) {
    row.get_document_mut(field)
        .unwrap()
        .get_document_mut("accepted")
        .unwrap()
        .insert("operation_id", operation_id);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn idle_reopen_samples_server_time_in_the_admission_session_only() {
    use crate::store::retained_reopen::mongo_fixtures::reopen_fixture;
    use mongodb::{
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
        Client,
    };
    use std::sync::{Arc, Mutex};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB required");
    let commands = Arc::new(Mutex::new(Vec::new()));
    let trace = commands.clone();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            trace
                .lock()
                .unwrap()
                .push((event.command_name, event.command));
        }
    }));
    let client = Client::with_options(options).unwrap();
    let name = format!("s1_reopen_clock_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let request = reopen_fixture(&store, "sbx_s1_reopen_clock").await;
    commands.lock().unwrap().clear();

    let accepted = super::super::admit(&store, request.clone()).await.unwrap();
    let fresh = std::mem::take(&mut *commands.lock().unwrap());
    assert_eq!(
        super::super::admit(&store, request).await.unwrap(),
        accepted
    );
    let replay = std::mem::take(&mut *commands.lock().unwrap());
    client.database(&name).drop().await.unwrap();

    let clock = fresh
        .iter()
        .filter(|(name, cmd)| name == "aggregate" && cmd.to_string().contains("now_ms"))
        .collect::<Vec<_>>();
    let [(_, clock)] = clock.as_slice() else {
        panic!("fresh admission must use one clock projection");
    };
    assert!(!clock.get_bool("autocommit").unwrap());
    let commit = fresh
        .iter()
        .find(|(name, _)| name == "commitTransaction")
        .map(|(_, cmd)| cmd)
        .expect("fresh admission must commit");
    assert_eq!(clock.get("lsid"), commit.get("lsid"));
    assert_eq!(clock.get("txnNumber"), commit.get("txnNumber"));
    assert!(clock.contains_key("txnNumber"));
    assert!(!fresh.iter().chain(&replay).any(|(name, _)| name == "hello"));
    assert!(!replay.iter().any(|(name, cmd)| name == "commitTransaction"
        || (name == "aggregate" && cmd.to_string().contains("now_ms"))));
}
