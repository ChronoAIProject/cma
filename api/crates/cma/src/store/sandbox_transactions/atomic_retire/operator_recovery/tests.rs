use super::*;
use crate::store::sandbox_operator_mongo_integration_tests::{agent, database, sandbox};
use layer2_core::agent_ownership::{WorkScope, PROTOCOL_VERSION};
use layer2_core::sandbox::store::{AgentStore, SandboxEventStore, SandboxStore};
use layer2_core::sandbox::{AgentStatus, SandboxEvent};
use mongodb::bson;

const AT: &str = "2026-10-01T00:00:00Z";

mod owner;

// Seed the durable output of the old admission independently of new ingress.
async fn legacy_parent(store: &MongoSandboxStore, original: &Sandbox) -> ActiveOpLease {
    let accepted = bson::DateTime::parse_rfc3339_str(AT)
        .unwrap()
        .timestamp_millis();
    let op_id = operator_retirement_operation_id(original);
    let lease = ActiveOpLease::successor(
        None,
        op_id.clone(),
        MajorOpKind::RetireSandbox,
        "original-member".into(),
        accepted,
    )
    .unwrap();
    let mut admitted = original.clone();
    admitted.begin_retirement(AT.into(), lease.clone()).unwrap();
    let mut row = crate::store::sandboxes::sandbox_document(&admitted, 1).unwrap();
    row.insert("op_lease", encode(&lease).unwrap());
    row.insert(
        "shard_id",
        i32::from(layer2_core::sandbox_shard_id(original.id.as_str())),
    );
    row.insert("operator_retirement_admission", doc! {
        "op_id": op_id, "op_fence": 1_i64,
        "predecessor": { "status": original.status.as_str(), "revision": original.revision as i64, "op_lease": Bson::Null }
    });
    if original.lifecycle.owner_slot_released {
        row.insert("owner_slot_released", true);
        row.insert(
            SLOT_RELEASE_ORIGIN,
            doc! {"op_id": Bson::Null, "op_fence": 3_i64},
        );
    }
    store.sandboxes.insert_one(row).await.unwrap();
    let event = SandboxEvent {
        sandbox_id: original.id.clone(),
        seq: 1,
        appended_at: AT.into(),
        kind: SandboxEventKind::StatusChanged {
            from: original.status,
            to: SandboxStatus::Retiring,
        },
    };
    store
        .sandbox_events
        .insert_one(crate::store::sandbox_events::event_document(&event).unwrap())
        .await
        .unwrap();
    lease
}

fn active_native_parent() -> Sandbox {
    let mut original = sandbox(
        "sbx_legacy_retire",
        "owner",
        "legacy",
        SandboxStatus::Active,
        "v1",
    );
    let home = crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home(
        &original.id,
    );
    let runtime = original.runtime.as_mut().unwrap();
    runtime.runtime_id = crate::sandbox::native_retire::original_native_runtime_id(&home).unwrap();
    runtime.runtime_version = home
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .uri
        .clone();
    original.lifecycle.home = Some(Box::new(home));
    original
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_operator_retirement_recovers_once_and_waits_for_original_cleanup() {
    let (client, db, store) = database("operator_recovery").await;
    let store = store
        .enable_agent_ownership("recovering-member".into())
        .await
        .unwrap();
    let original = active_native_parent();
    let home = original.lifecycle.home.as_ref().unwrap();
    let child = agent(&original, "agt_legacy", AgentStatus::Working);
    store.create_agent(child.clone()).await.unwrap();
    let lease = legacy_parent(&store, &original).await;
    let key = doc! {"_id": original.id.as_str()};
    let scope = WorkScope {
        member_instance_id: "recovering-member",
        protocol: PROTOCOL_VERSION,
        buckets: &[layer2_core::sandbox_shard_id(original.id.as_str())],
        placement_revision: 1,
    };
    let target = RetireTarget {
        sandbox_id: &original.id,
        owner: &original.owner,
        op_id: &lease.op_id,
        write_fence: lease.op_fence,
    };
    let now = bson::DateTime::now().timestamp_millis();
    for (field, invalid, valid) in [
        (
            "operator_retirement_admission.op_id",
            Bson::from("different"),
            Bson::from(&lease.op_id),
        ),
        (
            "operator_retirement_admission.op_fence",
            Bson::Int64(2),
            Bson::Int64(1),
        ),
        (
            "operator_retirement_admission.predecessor.revision",
            Bson::Int64(4),
            Bson::Int64(original.revision as i64),
        ),
    ] {
        store
            .sandboxes
            .update_one(key.clone(), doc! {"$set":{field:invalid}})
            .await
            .unwrap();
        if !field.ends_with("revision") {
            assert!(store
                .due_sealed_retirements(&scope, None, 10)
                .await
                .unwrap()
                .rows
                .is_empty());
        }
        assert!(store.seal_operator_retirement(&target, now).await.is_err());
        let row = store
            .sandboxes
            .find_one(key.clone())
            .await
            .unwrap()
            .unwrap();
        assert!(!row.contains_key(SEAL));
        assert_eq!(
            store.get_agent(&child.id).await.unwrap().unwrap().status,
            AgentStatus::Working
        );
        store
            .sandboxes
            .update_one(key.clone(), doc! {"$set":{field:valid}})
            .await
            .unwrap();
    }
    let rows = store
        .due_sealed_retirements(&scope, None, 10)
        .await
        .unwrap()
        .rows;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].needs_operator_seal);
    let (one, two) = tokio::join!(
        store.seal_operator_retirement(&target, now),
        store.seal_operator_retirement(&target, now)
    );
    one.unwrap();
    two.unwrap();
    let row = store
        .sandboxes
        .find_one(key.clone())
        .await
        .unwrap()
        .unwrap();
    let (parent, current, seal) = Seal::read_snapshot(&row).unwrap();
    assert_eq!(current, lease);
    assert_eq!(parent.revision, original.revision + 1);
    assert_eq!(
        seal.receipt.accepted_at_ms,
        bson::DateTime::parse_rfc3339_str(AT)
            .unwrap()
            .timestamp_millis()
    );
    assert_eq!(
        store.get_agent(&child.id).await.unwrap().unwrap().status,
        AgentStatus::Deleted
    );
    let events = store.sandbox_events(&original.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[1].kind,
        SandboxEventKind::AgentDeleted { agent_id: child.id }
    );
    assert_eq!(
        store
            .publish_retirement(&target, now, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(store.sandboxes.find_one(key).await.unwrap().unwrap(), row);
    assert!(
        !store
            .due_sealed_retirements(&scope, None, 10)
            .await
            .unwrap()
            .rows[0]
            .needs_operator_seal
    );
    let outbox = store.outbox_debts();
    let due = outbox.due_in(scope.buckets, now, 10).await.unwrap();
    assert_eq!(due.len(), 1);
    let debt = &due[0];
    use crate::store::outbox_debts::{AttemptResult, ClaimOutcome, DebtPayload, WriteDisposition};
    assert!(matches!(&debt.payload, DebtPayload::Home(target) if target.home == home.request));
    assert_eq!(
        debt.debt_key,
        lease
            .effect_keys(original.id.as_str())
            .compensation_debt_key(layer2_core::CompensationDebtKind::HomeStorageRelease)
    );
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(debt, "cleanup", now, now + 60000)
        .await
        .unwrap()
    else {
        panic!("expected original cleanup claim")
    };
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "test-provider-finality".into()
                },
                now
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(layer2_core::OutboxStatus::Settled)
    );
    assert!(matches!(
        store
            .publish_retirement(&target, now, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    let terminal = store.get_sandbox(&original.id).await.unwrap().unwrap();
    assert_eq!(terminal.revision, original.revision + 2);
    assert!(terminal.lifecycle.home.unwrap().released);
    client.database(&db).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_operator_retirement_with_no_effects_reaches_terminal_once() {
    let (client, db, store) = database("operator_empty").await;
    let store = store.enable_agent_ownership("worker".into()).await.unwrap();
    let original = sandbox(
        "sbx_legacy_empty",
        "owner",
        "empty",
        SandboxStatus::Paused,
        "v1",
    );
    let lease = legacy_parent(&store, &original).await;
    let target = RetireTarget {
        sandbox_id: &original.id,
        owner: &original.owner,
        op_id: &lease.op_id,
        write_fence: lease.op_fence,
    };
    let now = bson::DateTime::now().timestamp_millis();
    let worker = crate::sandbox::sealed_retirement_worker(std::sync::Arc::new(store.clone())).await;
    let routing = crate::agent_manager::shard_router::DispatchRouting::fixture();
    assert_eq!(
        worker
            .run_due_in(std::time::SystemTime::now(), &routing)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        worker
            .run_due_in(std::time::SystemTime::now(), &routing)
            .await
            .unwrap(),
        0
    );
    assert!(matches!(
        store
            .publish_retirement(&target, now, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    let events = store.sandbox_events(&original.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[1].kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Retiring,
            to: SandboxStatus::Retired
        }
    );
    let scope = WorkScope {
        member_instance_id: "worker",
        protocol: PROTOCOL_VERSION,
        buckets: &[layer2_core::sandbox_shard_id(original.id.as_str())],
        placement_revision: 1,
    };
    let due = store
        .due_retired_purges(&scope, None, 10, "9999-12-31T23:59:59Z")
        .await
        .unwrap();
    assert_eq!(due.rows.len(), 1);
    assert_eq!(due.rows[0].sandbox_id, original.id);
    assert!(!due.rows[0].needs_operator_seal);
    client.database(&db).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn operator_retirement_sweep_continues_after_a_refused_seal() {
    let (client, db, store) = database("operator_seal_sweep").await;
    let store = store.enable_agent_ownership("worker".into()).await.unwrap();
    let first = sandbox(
        "sbx_operator_a",
        "owner",
        "first",
        SandboxStatus::Paused,
        "v1",
    );
    let later = sandbox(
        "sbx_operator_b",
        "owner",
        "later",
        SandboxStatus::Paused,
        "v1",
    );
    legacy_parent(&store, &first).await;
    legacy_parent(&store, &later).await;
    let key = doc! { "_id": first.id.as_str() };
    let predecessor_revision = "operator_retirement_admission.predecessor.revision";
    let revision = i64::try_from(first.revision).unwrap();
    store
        .sandboxes
        .update_one(
            key.clone(),
            doc! { "$set": { (predecessor_revision): revision + 1 } },
        )
        .await
        .unwrap();
    let refused_before = store
        .sandboxes
        .find_one(key.clone())
        .await
        .unwrap()
        .unwrap();
    let worker = crate::sandbox::sealed_retirement_worker(std::sync::Arc::new(store.clone())).await;
    let routing = crate::agent_manager::shard_router::DispatchRouting::fixture();
    let now = std::time::SystemTime::now();

    assert!(matches!(
        worker.run_due_in(now, &routing).await,
        Err(SandboxStoreError::Corrupt(message)) if message == "unproven operator retirement admission"
    ));
    assert_eq!(
        store
            .sandboxes
            .find_one(key.clone())
            .await
            .unwrap()
            .unwrap(),
        refused_before
    );
    assert_eq!(
        store.sandbox_events(&first.id, 0, 10).await.unwrap().len(),
        1
    );
    let later_terminal = store.get_sandbox(&later.id).await.unwrap().unwrap();
    assert_eq!(later_terminal.status, SandboxStatus::Retired);

    store
        .sandboxes
        .update_one(key, doc! { "$set": { (predecessor_revision): revision } })
        .await
        .unwrap();
    assert_eq!(worker.run_due_in(now, &routing).await.unwrap(), 1);
    assert_eq!(worker.run_due_in(now, &routing).await.unwrap(), 0);
    assert_eq!(
        store.get_sandbox(&first.id).await.unwrap().unwrap().status,
        SandboxStatus::Retired
    );
    assert_eq!(
        store.get_sandbox(&later.id).await.unwrap().unwrap(),
        later_terminal
    );
    for id in [&first.id, &later.id] {
        let events = store.sandbox_events(id, 0, 10).await.unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[1].kind,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Retiring,
                to: SandboxStatus::Retired,
            }
        );
    }
    client.database(&db).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn malformed_leases_do_not_block_later_retirements_or_the_next_page() {
    let (client, db, store) = database("operator_paging").await;
    let store = store.enable_agent_ownership("worker".into()).await.unwrap();
    // With 50 damaged rows, restarting at the beginning after the first
    // healthy retirement would never reach the last healthy record.
    let damaged: Vec<_> = (0..50)
        .map(|n| {
            let id = format!("sbx_bad_{n:02}");
            doc! {
                "_id": &id, "owner": &id, "status":"retiring",
                "shard_id":i32::from(layer2_core::sandbox_shard_id(&id)),
                "op_lease": {"op_kind":"retire_sandbox","op_id":"retire","op_fence":1_i64},
                "operator_retirement_admission": {"op_id":"retire","op_fence":1_i64},
            }
        })
        .collect();
    store.sandboxes.insert_many(damaged.clone()).await.unwrap();
    let worker = crate::sandbox::sealed_retirement_worker(std::sync::Arc::new(store.clone())).await;
    let routing = crate::agent_manager::shard_router::DispatchRouting::fixture();
    let healthy = ["sbx_bad_47a", "sbx_ok_b"];
    for id in healthy {
        let original = sandbox(id, "owner", id, SandboxStatus::Paused, "v1");
        legacy_parent(&store, &original).await;
    }
    for id in healthy {
        assert_eq!(
            worker
                .run_due_in(std::time::SystemTime::now(), &routing)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            store
                .get_sandbox(&SandboxId(id.into()))
                .await
                .unwrap()
                .unwrap()
                .status,
            SandboxStatus::Retired
        );
    }
    for row in damaged {
        assert_eq!(
            store
                .sandboxes
                .find_one(doc! {"_id":row.get_str("_id").unwrap()})
                .await
                .unwrap()
                .unwrap(),
            row
        );
    }
    client.database(&db).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn legacy_failed_operator_retirement_preserves_slot_provenance() {
    let (client, db, store) = database("operator_failed").await;
    let store = store.enable_agent_ownership("worker".into()).await.unwrap();
    let mut original = sandbox(
        "sbx_legacy_failed",
        "owner",
        "failed",
        SandboxStatus::Provisioning,
        "v1",
    );
    original.runtime = None;
    original
        .transition(
            SandboxStatus::Failed,
            AT.into(),
            Some(layer2_core::sandbox::TypedFailure {
                class: "setup_failed".into(),
                detail: "synthetic failure".into(),
            }),
        )
        .unwrap();
    original.work.next_fence = 4;
    original.lifecycle.owner_slot_released = true;
    let lease = legacy_parent(&store, &original).await;
    let target = RetireTarget {
        sandbox_id: &original.id,
        owner: &original.owner,
        op_id: &lease.op_id,
        write_fence: lease.op_fence,
    };
    let now = bson::DateTime::now().timestamp_millis();
    store.seal_operator_retirement(&target, now).await.unwrap();
    let row = store
        .sandboxes
        .find_one(doc! {"_id": original.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.get_document(SLOT_RELEASE_ORIGIN).unwrap(),
        &doc! {"op_id": Bson::Null, "op_fence": 3_i64}
    );
    assert_eq!(
        row.get_i64("revision").unwrap() as u64,
        original.revision + 1
    );
    assert!(matches!(
        store
            .publish_retirement(&target, now, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    client.database(&db).drop().await.unwrap();
}
