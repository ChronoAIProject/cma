use super::*;
use crate::store::outbox_debts::{DebtResource, DebtWriter, Origin, OutboxDebtStore};
use layer2_core::SandboxId;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_home_debt_and_physical_slot_settle_together_after_reopen() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let database = mongodb::Client::with_uri_str(&uri)
        .await
        .unwrap()
        .database(&format!("home_quota_{}", uuid::Uuid::new_v4().simple()));
    let mut original = MongoSandboxStore::retained_pause_fixture_sandbox();
    let provider = native_suspension_tests::RecordingRetirementProvider::new(&mut original).await;
    let origin = Origin {
        resource: DebtResource::Sandbox(original.id.clone()),
        sandbox_id: original.id.clone(),
        owner_id: original.owner.clone(),
        op_id: "fixture-create".into(),
        op_fence: 1,
        write_fence: 2,
    };
    let parents = database.collection::<Document>("sandboxes");
    let sibling = SandboxId::generate();
    for id in [&original.id, &sibling] {
        parents.insert_one(doc! {
            "document_schema_version":1_i64, "_id":id.as_str(), "owner":original.owner.as_str(), "status":"failed",
            "record":{"name":"same-name","owner":original.owner.as_str(),"status":"failed"},
            "owner_slot_released":true, "revision":1_i64,
            "op_lease":{"op_id":&origin.op_id,"op_kind":"provision_sandbox","phase":"fencing_rollback",
                        "op_fence":2_i64,"admitted_fence":1_i64},
        }).await.unwrap();
    }
    let charged = MongoSandboxStore::physical_slot_filter_for_test(&original.owner);
    assert_eq!(parents.count_documents(charged.clone()).await.unwrap(), 2);
    let writer = OutboxDebtStore::new(&database);
    let home = original.lifecycle.home.as_deref().unwrap();
    let targets = crate::sandbox::home::original_home_targets(home).unwrap();
    let intent = crate::sandbox::home::retirement_home_intent(targets).unwrap();
    let now = writer.server_time_ms().await.unwrap();
    let mut tx = database.client().start_session().await.unwrap();
    tx.start_transaction().await.unwrap();
    writer
        .upsert_pending(&mut tx, &origin, &[intent], now)
        .await
        .unwrap();
    tx.commit_transaction().await.unwrap();
    let due = writer
        .due_in(&[sandbox_shard_id(original.id.as_str())], now, 2)
        .await
        .unwrap();
    let [debt] = due.as_slice() else {
        panic!("one original Home debt")
    };
    let ClaimOutcome::Claimed(claim) = writer
        .claim_in(debt, "worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("claim the original Home")
    };
    let evidence = settle_claimed_home(&provider.home_release(debt), debt, &claim, &|| true)
        .await
        .unwrap();
    assert!(provider.original_resources_absent());
    let deletes = provider.delete_count();
    assert!(deletes > 0);

    // Reject precisely the quota write after the provider confirmed absence.
    database
        .run_command(doc! {"collMod":"sandboxes",
        "validator":{"op_home_released":{"$ne":true}}})
        .await
        .unwrap();
    let first = writer.finish_claim(&claim, evidence.clone(), now).await;
    let rows =
        database.collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS);
    let key = doc! {"_id":&debt.debt_key};
    let pending = rows.find_one(key.clone()).await.unwrap().unwrap();
    assert_eq!(
        pending.get_str("status").unwrap(),
        "pending",
        "a failed physical-slot write must leave the original debt payable"
    );
    assert!(first.is_err());
    assert_eq!(parents.count_documents(charged.clone()).await.unwrap(), 2);
    assert_eq!(
        parents
            .count_documents(doc! {"op_home_released":true})
            .await
            .unwrap(),
        0
    );

    database
        .run_command(doc! {"collMod":"sandboxes","validator":{}})
        .await
        .unwrap();
    let reopened = mongodb::Client::with_uri_str(&uri)
        .await
        .unwrap()
        .database(database.name());
    let writer = OutboxDebtStore::new(&reopened);
    assert_eq!(
        writer
            .finish_claim(&claim, evidence.clone(), now)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let settled = rows.find_one(key.clone()).await.unwrap().unwrap();
    assert_eq!(settled.get_str("status").unwrap(), "settled");
    assert_eq!(
        writer.finish_claim(&claim, evidence, now).await.unwrap(),
        WriteDisposition::Superseded
    );
    assert_eq!(rows.find_one(key).await.unwrap().unwrap(), settled);
    assert_eq!(
        parents
            .count_documents(doc! {"_id":original.id.as_str(),"op_home_released":true})
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        parents
            .count_documents(doc! {"_id":sibling.as_str(),"op_home_released":{"$exists":false}})
            .await
            .unwrap(),
        1
    );
    assert_eq!(parents.count_documents(charged).await.unwrap(), 1);
    assert_eq!(provider.delete_count(), deletes);
    database.drop().await.unwrap();
}
