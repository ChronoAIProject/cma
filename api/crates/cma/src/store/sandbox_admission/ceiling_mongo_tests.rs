//! Operator ceilings share the retained-home transaction fence.
use super::owner_replicas::routed_store;
use super::*;
use crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION;
use layer2_core::admission::{AdmissionCeilings, ExistingReserve};

pub(super) fn fresh(index: usize) -> SandboxAdmission {
    let mut row = sandbox(&format!("sbx_ceiling_{index}"), "unused");
    row.owner = SubjectId::new(format!("ceiling-owner-{index}"));
    row.origin = SandboxOrigin::Manual;
    row.name = "capacity".into();
    SandboxAdmission::new(
        row,
        SandboxAdmissionName::Allocate("capacity".into()),
        8,
        NOW.into(),
    )
    .unwrap()
}

pub(super) async fn configure(store: &MongoSandboxStore, ceilings: AdmissionCeilings) {
    crate::store::MongoRegistrationCapacityStore::open(
        &store.client,
        &store.sandboxes.namespace().db,
        true,
    )
    .await
    .unwrap();
    crate::store::settings_barrier::test_support::set_ceilings(
        &store.client,
        &store.sandboxes.namespace().db,
        ceilings,
    )
    .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn fifty_one_hundred_and_two_hundred_owners_cannot_overshoot_the_last_home() {
    for n in [50, 100, 200] {
        let (client, name) = database("home_boundary").await;
        let store = routed_store(&client, &name).await;
        store.admit_sandbox(fresh(n)).await.unwrap();
        configure(
            &store,
            AdmissionCeilings {
                retained_homes: Some(2),
                ..Default::default()
            },
        )
        .await;
        let other = routed_store(&client, &name).await;
        let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(n));
        let results = futures_util::future::join_all((0..n).map(|index| {
            let store = if index % 2 == 0 {
                store.clone()
            } else {
                other.clone()
            };
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                store.admit_sandbox(fresh(index)).await
            }
        }))
        .await;
        let mut admitted = 0;
        let mut refused = 0;
        for result in results {
            match result {
                Ok(SandboxAdmissionResult::Created(_)) => admitted += 1,
                Err(SandboxStoreError::GlobalCapacityReached) => refused += 1,
                other => panic!("unexpected home outcome at N={n}: {other:?}"),
            }
        }
        assert_eq!((admitted, refused), (1, n - 1));
        eprintln!("retained_homes N={n} existing=1 limit=2 admitted={admitted} refused={refused} overshoot=0");
        assert_eq!(store.sandboxes.count_documents(doc! {}).await.unwrap(), 2);
        assert_eq!(
            store.sandbox_events.count_documents(doc! {}).await.unwrap(),
            2
        );
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn missing_placement_does_not_consume_the_last_home() {
    let (client, name) = database("missing_placement").await;
    let owner = routed_store(&client, &name).await;
    configure(
        &owner,
        AdmissionCeilings {
            retained_homes: Some(1),
            ..Default::default()
        },
    )
    .await;
    let unplaced = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        unplaced.admit_sandbox(fresh(0)).await.unwrap_err(),
        SandboxStoreError::Unavailable("Sandbox create placement is unavailable".into())
    );
    assert_eq!(owner.sandboxes.count_documents(doc! {}).await.unwrap(), 0);
    assert_eq!(
        owner.sandbox_events.count_documents(doc! {}).await.unwrap(),
        0
    );
    assert!(matches!(
        owner.admit_sandbox(fresh(1)).await.unwrap(),
        SandboxAdmissionResult::Created(_)
    ));
    assert_eq!(
        owner.admit_sandbox(fresh(2)).await.unwrap_err(),
        SandboxStoreError::GlobalCapacityReached
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn public_home_refusal_preserves_existing_reserve_and_lowering_keeps_rows() {
    let (client, name) = database("home_reserve").await;
    let store = routed_store(&client, &name).await;
    configure(
        &store,
        AdmissionCeilings {
            retained_homes: Some(2),
            existing_reserve: ExistingReserve {
                retained_homes: Some(1),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .await;
    store.admit_sandbox(fresh(0)).await.unwrap();
    store
        .sandbox_admissions
        .insert_one(doc! {
            "_id": {"scope": "registration", "subject": fresh(1).sandbox.owner.as_str()},
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
            "registered_at": 100_i64,
        })
        .await
        .unwrap();
    assert_eq!(
        store.admit_sandbox(fresh(1)).await.unwrap_err(),
        SandboxStoreError::GlobalCapacityReached
    );
    store.admit_sandbox(fresh(2)).await.unwrap();
    configure(
        &store,
        AdmissionCeilings {
            retained_homes: Some(1),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(
        store.admit_sandbox(fresh(3)).await.unwrap_err(),
        SandboxStoreError::GlobalCapacityReached
    );
    assert_eq!(store.sandboxes.count_documents(doc! {}).await.unwrap(), 2);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn deployment_home_cap_wins_and_admitted_launch_keeps_its_original_rule() {
    let (client, name) = database("home_hard_cap").await;
    let store = routed_store(&client, &name)
        .await
        .with_global_sandbox_limit(1);
    configure(
        &store,
        AdmissionCeilings {
            retained_homes: Some(9),
            ..Default::default()
        },
    )
    .await;
    store.admit_sandbox(fresh(0)).await.unwrap();
    assert_eq!(
        store.admit_sandbox(fresh(1)).await.unwrap_err(),
        SandboxStoreError::GlobalCapacityReached
    );
    configure(
        &store,
        AdmissionCeilings {
            retained_homes: Some(0),
            ..Default::default()
        },
    )
    .await;
    let unlimited_deployment = store.clone().with_global_sandbox_limit(0);
    assert_eq!(
        unlimited_deployment
            .admit_sandbox(fresh(2))
            .await
            .unwrap_err(),
        SandboxStoreError::GlobalCapacityReached
    );
    let mut continuation = fresh(3);
    continuation.sandbox.origin = SandboxOrigin::Trigger {
        launch_id: "admitted-launch".into(),
    };
    let continuation =
        SandboxAdmission::new(continuation.sandbox, continuation.name, 8, NOW.into()).unwrap();
    unlimited_deployment
        .admit_sandbox(continuation.clone())
        .await
        .unwrap();
    assert!(matches!(
        unlimited_deployment
            .admit_sandbox(continuation)
            .await
            .unwrap(),
        SandboxAdmissionResult::Existing(_)
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn unreadable_ceilings_close_only_fresh_home_admission() {
    let (client, name) = database("home_unreadable").await;
    let store = routed_store(&client, &name).await;
    crate::store::MongoRegistrationCapacityStore::open(&client, &name, true)
        .await
        .unwrap();
    store
        .budget_settings
        .update_one(
            doc! {"_id": "platform"},
            doc! {"$set": {"admission_ceilings": "unreadable"}},
        )
        .await
        .unwrap();
    assert_eq!(
        store.admit_sandbox(fresh(0)).await.unwrap_err(),
        SandboxStoreError::GlobalCapacityReached
    );
    let mut continued = fresh(1).sandbox;
    continued.origin = SandboxOrigin::Trigger {
        launch_id: "accepted-before-corruption".into(),
    };
    store
        .admit_sandbox(
            SandboxAdmission::new(
                continued,
                SandboxAdmissionName::Allocate("capacity".into()),
                8,
                NOW.into(),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn unset_home_ceiling_still_fences_settings_without_counting_global_capacity() {
    use crate::store::sandboxes::capacity::{charged_owner_slots, owner_physical_slots};
    use mongodb::event::{command::CommandEvent, EventHandler};
    use mongodb::options::ClientOptions;
    let trace = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = trace.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            observed
                .lock()
                .unwrap()
                .push((event.command_name, event.command));
        }
    }));
    let client = Client::with_options(options).unwrap();
    let name = format!("cma_home_zero_commands_{}", uuid::Uuid::new_v4().simple());
    let store = routed_store(&client, &name).await;
    trace.lock().unwrap().clear();
    store.admit_sandbox(fresh(0)).await.unwrap();
    let missing = trace.lock().unwrap().clone();
    store.budget_settings.update_one(doc! {"_id": "platform"}, doc! {"$set": {"admission_ceilings": mongodb::bson::serialize_to_bson(&layer2_core::admission::AdmissionCeilingsState::default()).unwrap()}}).await.unwrap();
    trace.lock().unwrap().clear();
    store.admit_sandbox(fresh(1)).await.unwrap();
    let unset = trace.lock().unwrap().clone();
    assert_eq!(
        missing.iter().map(|(name, _)| name).collect::<Vec<_>>(),
        unset.iter().map(|(name, _)| name).collect::<Vec<_>>()
    );
    assert_eq!(
        store
            .sandbox_admissions
            .count_documents(doc! {"_id": {"scope": "global_sandbox_capacity"}})
            .await
            .unwrap(),
        0
    );
    for (index, commands) in [&missing, &unset].into_iter().enumerate() {
        let owner = fresh(index).sandbox.owner;
        let owner_id = doc! { "_id": owner.as_str() };
        // The quota is projected from the owner fence. Release acknowledgement
        // still verifies that same owner's ledger once inside the transaction.
        let fences: Vec<_> = commands
            .iter()
            .filter(|(_, c)| c.get_str("findAndModify").ok() == Some("sandbox_admissions"))
            .map(|(_, c)| c)
            .collect();
        assert_eq!(fences.len(), 1);
        assert_eq!(fences[0].get_document("query").unwrap(), &owner_id);
        assert_eq!(
            fences[0].get_document("fields").unwrap(),
            &doc! { "owner_quota": 1 }
        );
        let ledger_reads: Vec<_> = commands
            .iter()
            .filter(|(_, c)| c.get_str("find").ok() == Some("sandbox_admissions"))
            .map(|(_, c)| c.get_document("filter").unwrap())
            .collect();
        assert_eq!(ledger_reads, [&owner_id]);

        let counts: Vec<_> = commands
            .iter()
            .filter(|(_, c)| c.get_str("aggregate").ok() == Some("sandboxes"))
            .map(|(_, c)| {
                c.get_array("pipeline").unwrap()[0]
                    .as_document()
                    .unwrap()
                    .get_document("$match")
                    .unwrap()
            })
            .collect();
        assert_eq!(
            counts,
            [
                &charged_owner_slots(owner.as_str()),
                &owner_physical_slots(owner.as_str()),
            ]
        );
    }
    assert_eq!(
        unset
            .iter()
            .filter(|(_, command)| command.get_str("find").ok() == Some("platform_settings"))
            .count(),
        1
    );
    assert_eq!(
        unset
            .iter()
            .filter(|(_, command)| command.get_str("update").ok() == Some("platform_settings"))
            .count(),
        1
    );
    let settings = store
        .budget_settings
        .find_one(doc! {"_id": "platform"})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settings.get_i64("admission_policy_fence").unwrap(), 2);
    assert_eq!(settings.get_i64("revision").unwrap(), 0);
    client.database(&name).drop().await.unwrap();
}

#[path = "cutoff_mongo_tests.rs"]
mod cutoff;
