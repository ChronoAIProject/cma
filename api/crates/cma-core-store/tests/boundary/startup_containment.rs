use cma_core_store::sandbox_storage::startup_containment::hold_corrupt_reservation;
use layer2_core::sandbox::store::SandboxStoreError;

#[test]
fn only_a_damaged_reservation_is_held_and_reported() {
    let damaged = SandboxStoreError::Corrupt("bad reservation".into());
    let unavailable = SandboxStoreError::Unavailable("offline".into());
    for (containment, error, expected) in [
        (true, &damaged, true),
        (false, &damaged, false),
        (true, &unavailable, false),
        (true, &SandboxStoreError::Conflict, false),
    ] {
        let mut reports = 0;
        assert_eq!(
            hold_corrupt_reservation(containment, error, || reports += 1),
            expected
        );
        assert_eq!(reports, usize::from(expected));
    }
}

#[tokio::test]
async fn legacy_warm_read_uses_exact_live_states_in_both_fields() {
    use super::played_server::{self, page, refused, take};
    use cma_core_store::sandbox_storage::startup_containment::legacy_warm_residue;
    use layer2_core::SandboxId;
    use mongodb::bson::doc;

    let (client, server) = played_server::start().await;
    let rows = client
        .database(played_server::DATABASE)
        .collection("warm_sandboxes");
    let id = SandboxId("sbx_legacy".into());
    for (reply, expected) in [
        (page(vec![doc! {"_id": id.as_str()}]), Ok(true)),
        (page(vec![]), Ok(false)),
        (refused(), Err(())),
    ] {
        server.lock().unwrap().find("warm_sandboxes", reply);
        let result = legacy_warm_residue(&rows, &id).await;
        if expected.is_err() {
            assert!(
                matches!(result, Err(SandboxStoreError::Unavailable(ref message)) if message.contains("refused"))
            );
        }
        assert_eq!(result.map_err(|_| ()), expected);
        let commands = take(&server);
        assert_eq!(commands.len(), 1);
        let command = &commands[0];
        assert_eq!(command.get_str("find").unwrap(), "warm_sandboxes");
        assert_eq!(
            command.get_document("projection").unwrap(),
            &doc! {"_id": 1}
        );
        assert_eq!(
            command.get_document("filter").unwrap(),
            &doc! {
                "_id": "sbx_legacy",
                "$or": [
                    {"state": {"$in": ["preparing", "installing", "ready", "retiring"]}},
                    {"record.state": {"$in": ["preparing", "installing", "ready", "retiring"]}},
                ],
            }
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI for a disposable replica set"]
async fn legacy_warm_live_states_hold_only_the_requested_sandbox() {
    use cma_core_store::sandbox_storage::startup_containment::legacy_warm_residue;
    use layer2_core::SandboxId;
    use mongodb::{
        bson::{doc, Document},
        Client,
    };

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB replica set");
    let client = Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!("legacy_warm_{}", uuid::Uuid::new_v4().simple()));
    let rows = db.collection::<Document>("warm_sandboxes");
    for state in [
        "preparing",
        "installing",
        "ready",
        "retiring",
        "retired",
        "released",
    ] {
        rows.insert_many([
            doc! {"_id": format!("top_{state}"), "state": state},
            doc! {"_id": format!("nested_{state}"), "record": {"state": state}},
        ])
        .await
        .unwrap();
    }
    rows.insert_one(doc! {"_id": "missing"}).await.unwrap();

    for (state, expected) in [
        ("preparing", true),
        ("installing", true),
        ("ready", true),
        ("retiring", true),
        ("retired", false),
        ("released", false),
    ] {
        for field in ["top", "nested"] {
            let id = SandboxId(format!("{field}_{state}"));
            assert_eq!(
                legacy_warm_residue(&rows, &id).await.unwrap(),
                expected,
                "{id}"
            );
        }
    }
    for id in ["missing", "absent"] {
        assert!(!legacy_warm_residue(&rows, &SandboxId(id.into()))
            .await
            .unwrap());
    }
    db.drop().await.unwrap();
}
