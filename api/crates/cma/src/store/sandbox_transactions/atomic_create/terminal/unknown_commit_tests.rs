use super::*;
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase},
    SandboxStatus,
};
use mongodb::{
    bson::doc,
    event::{command::CommandEvent, EventHandler},
    options::{ClientOptions, ReadConcern, WriteConcern},
    Client,
};
use std::sync::{Arc, Mutex};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn uncertain_create_rollback_readback_requires_typed_owner_custody() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let client = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_rollback_check_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let rows = database.collection::<Document>("sandboxes");
    let id = "sbx_fixture_rollback_readback";
    let mut lease = ActiveOpLease::successor(
        None,
        "fixture-create-op".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture-prep-member".into(),
        1_000,
    )
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    let terminal = doc! {"op_fence": 1_i64, "sha256": "a".repeat(64)};
    let mut failed = crate::store::sandbox_mongo_integration_tests::sandbox(id);
    failed
        .transition(
            SandboxStatus::Failed,
            layer2_core::now_rfc3339(),
            Some(layer2_core::sandbox::TypedFailure {
                class: "sandbox_create_refused".into(),
                detail: "Sandbox creation did not complete".into(),
            }),
        )
        .unwrap();
    let mut valid = crate::store::sandboxes::sandbox_document(&failed, 1).unwrap();
    valid.insert("op_lease", bson::serialize_to_document(&lease).unwrap());
    valid.insert("op_terminal_result", &terminal);
    let replay = predicate(doc! {
        "_id": id, "op_lease.op_id": &lease.op_id,
        "op_lease.op_kind": "provision_sandbox", "op_lease.op_fence": 1_i64,
        "op_terminal_result": &terminal,
    });
    let commands = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&commands);
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            observed
                .lock()
                .unwrap()
                .push((event.command_name, event.command));
        }
    }));
    let monitored = Client::with_options(options).unwrap();
    let store = MongoSandboxStore::open(&monitored, &name).await.unwrap();
    rows.insert_one(valid.clone())
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();

    let mut session = store.client.start_session().await.unwrap();
    for corrupt in [
        Some(doc! {"$unset": {"op_lease.owner_member": ""}}),
        Some(doc! {"$set": {"op_lease.owner_member": 7_i64}}),
        Some(doc! {"$set": {"op_lease.owner_member": "fixture-other-member"}}),
        Some(
            doc! {"$set": {"op_lease.owner_member": &lease.owner_member},
            "$unset": {"document_schema_version": ""}},
        ),
        None,
    ] {
        if let Some(update) = &corrupt {
            let changed = rows
                .update_one(doc! {"_id": id}, update.clone())
                .write_concern(WriteConcern::majority())
                .await
                .unwrap();
            assert_eq!(changed.modified_count, 1);
        } else {
            let restored = rows
                .replace_one(doc! {"_id": id}, valid.clone())
                .write_concern(WriteConcern::majority())
                .await
                .unwrap();
            assert_eq!(restored.modified_count, 1);
        }
        let before = store
            .sandboxes
            .find_one(replay.clone())
            .session(&mut session)
            .read_concern(ReadConcern::majority())
            .await
            .unwrap()
            .expect("the exact terminal predicate must still match");
        assert!(session.operation_time().is_some());
        commands.lock().unwrap().clear();
        let result = confirm_unknown(
            &store,
            &session,
            &lease,
            &replay,
            None,
            mongodb::error::Error::custom("fixture uncertain commit acknowledgement"),
        )
        .await;
        if corrupt.is_some() {
            assert!(
                matches!(result, Err(SandboxStoreError::Corrupt(_))),
                "{result:?}"
            );
        } else {
            assert_eq!(result.unwrap(), Confirmed::Replayed(()));
        }
        {
            let observed = commands.lock().unwrap();
            assert!(observed.iter().any(|(name, _)| name == "find"));
            assert!(
                observed.iter().all(|(name, command)| {
                    matches!(name.as_str(), "find" | "endSessions")
                        && !command.contains_key("startTransaction")
                }),
                "uncertain readback sent unexpected Mongo commands"
            );
        }
        assert_eq!(
            rows.find_one(doc! {"_id": id}).await.unwrap().unwrap(),
            before
        );
    }
    database.drop().await.unwrap();
}

#[test]
fn accepted_rollback_home_uses_the_original_receipts() {
    let original = HomeVolumeReceipt {
        native_authority: None,
        volume_id: "fixture-volume".into(),
        request_sha256: "a".repeat(64),
        storage_reference: "fixture-storage".into(),
        storage_generation: "original-generation".into(),
    };
    let changed = HomeVolumeReceipt {
        storage_generation: "different-generation".into(),
        ..original.clone()
    };
    assert!(matches_retained_rollback_home_receipt(
        Some(&original),
        &original.clone(),
    ));
    assert!(!matches_retained_rollback_home_receipt(
        Some(&original),
        &changed,
    ));
    assert!(!matches_retained_rollback_home_receipt(None, &original));
}
