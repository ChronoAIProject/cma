use super::*;
use crate::store::sandbox_admission_mongo_integration_tests::sandbox;

async fn reconcile(
    store: &MongoSandboxStore,
    admission: &SandboxAdmission,
    receipt: &AdmissionReceipt,
) -> Result<Option<SandboxAdmissionResult>, SandboxStoreError> {
    let core = store.core();
    core.reconcile_sandbox_admission(admission, receipt, ADMISSION_ROWS)
        .await
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn unknown_sandbox_admission_reconciles_only_the_original_evidence() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("CHRONO_TEST_MONGODB_URI must name a MongoDB replica set");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = format!("cma_admission_readback_{}", uuid::Uuid::new_v4().simple());
    let store = MongoSandboxStore::open(&client, &database).await.unwrap();

    for (origin, has_durable_origin) in [
        (SandboxOrigin::Manual, false),
        (
            SandboxOrigin::Trigger {
                launch_id: "launch-readback".into(),
            },
            true,
        ),
    ] {
        let mut requested = sandbox("sbx_commit_readback", "launch-readback");
        requested.origin = origin;
        let admission = SandboxAdmission::new(
            requested.clone(),
            layer2_core::sandbox::store::SandboxAdmissionName::Exact(requested.name.clone()),
            1,
            requested.created_at.clone(),
        )
        .unwrap();
        let expected_event = SandboxEvent {
            sandbox_id: requested.id.clone(),
            seq: 1,
            appended_at: admission.event_at.clone(),
            kind: SandboxEventKind::Created,
        };
        let receipt = AdmissionReceipt::Created {
            sandbox: requested.clone(),
            event: expected_event.clone(),
            prepared_outcome: "miss",
        };
        store
            .sandboxes
            .insert_one(
                admitted_sandbox_document(
                    &requested,
                    1,
                    &admission.name,
                    &admission.admission_fingerprint,
                )
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(reconcile(&store, &admission, &receipt).await.unwrap(), None);

        let mut stored_event = expected_event.clone();
        stored_event.appended_at = "2026-09-05T00:01:00Z".into();
        let document = event_document(&stored_event).unwrap();
        let event_id = document.get_str("_id").unwrap().to_owned();
        store.sandbox_events.insert_one(document).await.unwrap();
        assert_eq!(reconcile(&store, &admission, &receipt).await.unwrap(), None);

        store
            .sandbox_events
            .replace_one(
                doc! { "_id": &event_id },
                event_document(&expected_event).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            reconcile(&store, &admission, &receipt).await.unwrap(),
            Some(SandboxAdmissionResult::Created(requested.clone()))
        );

        let mut changed_snapshot = requested.clone();
        changed_snapshot.last_activity_at = "2026-09-05T00:01:00Z".into();
        let changed_receipt = AdmissionReceipt::Created {
            sandbox: changed_snapshot,
            event: expected_event.clone(),
            prepared_outcome: "miss",
        };
        let result = reconcile(&store, &admission, &changed_receipt)
            .await
            .unwrap();
        assert_eq!(
            result,
            has_durable_origin.then(|| SandboxAdmissionResult::Created(requested.clone()))
        );

        let mut other_attempt = requested.clone();
        other_attempt.id = layer2_core::ids::SandboxId("sbx_other_attempt".into());
        let other_admission = SandboxAdmission::new(
            other_attempt.clone(),
            admission.name.clone(),
            admission.live_limit,
            admission.event_at.clone(),
        )
        .unwrap();
        let competing_receipt = AdmissionReceipt::Created {
            event: SandboxEvent {
                sandbox_id: other_attempt.id.clone(),
                ..expected_event
            },
            sandbox: other_attempt,
            prepared_outcome: "hit",
        };
        let result = reconcile(&store, &other_admission, &competing_receipt)
            .await
            .unwrap();
        if has_durable_origin {
            assert_eq!(result, Some(SandboxAdmissionResult::Existing(requested)));
        } else {
            assert_eq!(result, None);
        }

        store
            .sandbox_events
            .delete_one(doc! { "_id": &event_id })
            .await
            .unwrap();
        store
            .sandboxes
            .delete_one(doc! { "_id": admission.sandbox.id.as_str() })
            .await
            .unwrap();
    }
    client.database(&database).drop().await.unwrap();
}
