use std::{net::IpAddr, time::Duration};

use cma_core_store::{
    channel_storage_retention::required,
    retirement_archive::{activity, budget, evidence::pending},
    rules::{commit_plan, confirms_archive_commit, CommitObservation, CommitPlan, CommitReceipt},
    transaction_page,
};
use cma_kit_mongo::transactions::CommitFailure;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{ClientOptions, ServerAddress},
    Client,
};

fn read_receipt(document: &Document) -> Option<CommitReceipt<'_>> {
    Some(CommitReceipt {
        manifest: document.get_str("manifest").ok()?,
        custody: document.get_str("custody").ok()?,
        verification: document.get_str("verification").ok()?,
    })
}

#[test]
fn agreement_control_refuses_missing_and_changed_receipts() {
    let receipt = doc! {"manifest":"manifest-a", "custody":"custody-1", "verification":"first"};
    let expected = Some(read_receipt(&receipt).unwrap());
    let mut changed = receipt.clone();
    changed.insert("verification", "second");
    assert!(!confirms_archive_commit(expected, None));
    assert!(!confirms_archive_commit(expected, read_receipt(&changed)));
    assert!(confirms_archive_commit(expected, read_receipt(&receipt)));
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI for a disposable loopback replica set"]
async fn archive_census_and_ambiguous_commit_agree_with_snapshot_readback() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("replica-set fixture URI");
    let mut options = ClientOptions::parse(uri).await.expect("parse fixture URI");
    assert!(options.direct_connection == Some(true) && options.credential.is_none());
    assert!(
        matches!(options.hosts.as_slice(), [ServerAddress::Tcp { host, .. }]
        if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()))
    );

    let admin = Client::with_options(options.clone())
        .unwrap()
        .database("admin");
    let fixture = format!("core_store_{}", uuid::Uuid::new_v4().simple());
    options.app_name = Some(fixture.clone());
    options.server_selection_timeout = Some(Duration::from_secs(5));
    let client = Client::with_options(options).unwrap();
    let db = client.database(&fixture);
    for name in [
        "archive",
        "activity",
        "bridge_allocations",
        "model_budget_reservations",
    ] {
        db.create_collection(name).await.unwrap();
    }
    let allocations = db.collection::<Document>("bridge_allocations");
    allocations
        .insert_one(doc! {
            "_id":"root", "creates_sandbox":true,
            "record":{"placement":{"target":{"sandbox_id":"s_root"}}},
        })
        .await
        .unwrap();
    assert!(required(&db, "s_root", None, None).await.unwrap());
    assert!(!required(&db, "s_other", None, None).await.unwrap());
    assert!(required(
        &db,
        "s_other",
        Some(&doc! {"channel_history_seal": null}),
        None
    )
    .await
    .unwrap());

    let events = db.collection::<Document>("activity");
    events
        .insert_many([
            doc! {"_id":1, "record":{"target":{"kind":"resource", "id":"sandbox:s_root"}}},
            doc! {"_id":2, "record":{"target":{"kind":"resource", "id":"/api/v1/agents/a1/log"}}},
            doc! {"_id":3, "record":{"target":{"kind":"resource", "id":"/api/v1/agents/a2/log"}}},
        ])
        .await
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    cma_kit_mongo::session::start_snapshot_transaction(&mut session)
        .await
        .unwrap();
    let filter = activity::selection(
        &db,
        &["a1".to_owned()],
        &["s_root".to_owned()],
        &mut session,
    )
    .await
    .unwrap();
    budget::require_known_shapes(&db, &mut session)
        .await
        .unwrap();
    let mut cursor = events
        .find(filter)
        .sort(doc! {"_id":1})
        .session(&mut session)
        .await
        .unwrap();
    let selected = transaction_page::collect(cursor.stream(&mut session), 2)
        .await
        .unwrap();
    assert_eq!(
        selected
            .iter()
            .map(|row| row.get_i32("_id").unwrap())
            .collect::<Vec<_>>(),
        [1, 2]
    );

    let archive = db.collection::<Document>("archive");
    let row = doc! {
        "_id":"archive-1", "record":{"lifecycle":{}},
        "manifest":"manifest-1", "custody":"custody-1", "verification":"verification-1",
    };
    archive
        .insert_one(row.clone())
        .session(&mut session)
        .await
        .unwrap();
    admin.run_command(doc! {
        "configureFailPoint":"failCommand", "mode":{"times":1_i32}, "data":{
            "appName":&fixture, "failCommands":["commitTransaction"],
            "writeConcernError":{"code":50_i32, "codeName":"MaxTimeMSExpired", "errmsg":"fixture ambiguous commit"},
        },
    }).await.unwrap();
    let committed = session.commit_transaction().await;
    admin
        .run_command(doc! {"configureFailPoint":"failCommand", "mode":"off"})
        .await
        .unwrap();
    assert!(matches!(
        committed.map_err(CommitFailure::from),
        Err(CommitFailure::Unknown(_))
    ));
    let at = session
        .operation_time()
        .expect("ambiguous commit operation time");
    assert_eq!(
        commit_plan(CommitObservation::Ambiguous(Some(at))),
        CommitPlan::ReadSnapshotAt(at)
    );
    let expected = Some(read_receipt(&row).unwrap());
    assert!(!confirms_archive_commit(expected, None));
    let mut readback = client
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .unwrap();
    let mut matching = archive
        .find(doc! {"_id":"archive-1"})
        .session(&mut readback)
        .await
        .unwrap();
    let observed = matching.stream(&mut readback).try_next().await.unwrap();
    assert_eq!(observed, Some(row.clone()));
    assert!(confirms_archive_commit(
        expected,
        observed.as_ref().and_then(read_receipt)
    ));
    assert_eq!(
        pending(observed.as_ref().unwrap(), |_, _, _| panic!("ordinary row")),
        Ok(false)
    );
    assert_eq!(archive.count_documents(doc! {}).await.unwrap(), 1);
    events
        .insert_many([
            doc! {"_id":4, "record":{"target":{"kind":"account", "id":"/api/v1/agents/%61/log"}}},
            doc! {"_id":5, "record":{"target":{"kind":"resource", "id":"a1"}}},
            doc! {"_id":6, "record":{"target":{"kind":"resource", "id":"/api/v1/agents/a10/log"}}},
        ])
        .await
        .unwrap();
    let mut live = client.start_session().await.unwrap();
    let filter = activity::selection(&db, &["a1".to_owned()], &["s_root".to_owned()], &mut live)
        .await
        .unwrap();
    let mut cursor = events
        .find(filter)
        .sort(doc! {"_id":1})
        .session(&mut live)
        .await
        .unwrap();
    let selected = cursor
        .stream(&mut live)
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    assert_eq!(
        selected
            .iter()
            .map(|row| row.get_i32("_id").unwrap())
            .collect::<Vec<_>>(),
        [1, 2, 5]
    );
    events
        .insert_one(
            doc! {"_id":7, "record":{"target":{"kind":"resource", "id":"/api/v1/agents/%61/log"}}},
        )
        .await
        .unwrap();
    assert_eq!(
        activity::selection(&db, &["a1".to_owned()], &["s_root".to_owned()], &mut live).await,
        Err("retirement archive command refused or incomplete; reconcile the original operation")
    );
    let budgets = db.collection::<Document>("model_budget_reservations");
    budgets
        .insert_many([
            doc! {"_id": "stop:a1:0", "record": "blocked"},
            doc! {"_id": "platform-counter:9223372036854775807:15"},
            doc! {"_id": "platform:2024-02-29T23:59:59Z"},
        ])
        .await
        .unwrap();
    assert_eq!(budget::require_known_shapes(&db, &mut live).await, Ok(()));
    for invalid in [
        doc! {"_id": "stop:a1:1", "record": ["blocked"]},
        doc! {"_id": "platform-counter:9223372036854775808:15"},
        doc! {"_id": "platform-counter:0:16"},
        doc! {"_id": "platform:2023-02-29T00:00:00Z"},
    ] {
        let id = invalid.get_str("_id").unwrap().to_owned();
        budgets.insert_one(invalid).await.unwrap();
        assert_eq!(
            budget::require_known_shapes(&db, &mut live).await,
            Err("retirement archive command refused or incomplete; reconcile the original operation")
        );
        budgets.delete_one(doc! {"_id": id}).await.unwrap();
    }
    db.drop().await.unwrap();
}
