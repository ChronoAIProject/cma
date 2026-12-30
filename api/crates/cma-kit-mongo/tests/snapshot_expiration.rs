use std::{net::IpAddr, time::Duration};

use cma_kit_mongo::snapshot_read::{Snapshot, SnapshotReadError};
use mongodb::{
    bson::{doc, Bson, Document, Timestamp},
    error::ErrorKind,
    options::{ClientOptions, ServerAddress},
    Client,
};

#[tokio::test]
#[ignore = "requires a disposable MongoDB 8.0.13 replica set with one-second snapshot history"]
async fn expired_history_rejects_a_pinned_command_and_driver_session() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_SNAPSHOT_EXPIRY_URI")
        .expect("set the URI for the disposable snapshot-expiry replica set");
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    assert!(
        options.direct_connection == Some(true)
            && options.credential.is_none()
            && matches!(
                options.hosts.as_slice(),
                [ServerAddress::Tcp { host, .. }]
                    if host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
            ),
        "snapshot history test requires a directly connected loopback fixture"
    );
    options.server_selection_timeout = Some(Duration::from_secs(5));
    let client = Client::with_options(options).unwrap();
    let name = format!("snapshot_expiry_{}", uuid::Uuid::new_v4().simple());
    let database = client.database(&name);
    let admin = client.database("admin");
    let version = admin.run_command(doc! {"buildInfo": 1}).await.unwrap();
    assert_eq!(version.get_str("version").unwrap(), "8.0.13");
    let parameters = admin
        .run_command(doc! {"getParameter":1, "minSnapshotHistoryWindowInSeconds":1})
        .await
        .unwrap();
    assert_eq!(
        parameters
            .get_i32("minSnapshotHistoryWindowInSeconds")
            .unwrap(),
        1
    );

    database
        .run_command(doc! {
            "insert":"entries", "documents":[{"_id":1,"version":0}],
            "writeConcern":{"w":"majority"}
        })
        .await
        .unwrap();
    let entries = database.collection::<Document>("entries");
    let mut original = client.start_session().snapshot(true).await.unwrap();
    assert_eq!(
        entries
            .find_one(doc! {"_id":1})
            .session(&mut original)
            .await
            .unwrap(),
        Some(doc! {"_id":1,"version":0}),
    );
    let time = original.snapshot_time().unwrap();
    drop(original);

    let read_at = |time: Timestamp| {
        doc! {
            "find":"entries", "filter":{"_id":1}, "singleBatch":true, "maxTimeMS":5000,
            "readConcern":{"level":"snapshot", "atClusterTime":time}
        }
    };
    let old = database.run_command(read_at(time)).await.unwrap();
    assert_eq!(
        old.get_document("cursor")
            .unwrap()
            .get_array("firstBatch")
            .unwrap(),
        &[Bson::Document(doc! {"_id":1,"version":0})],
    );

    let mut plain_error = None;
    for version in 1..=90 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        database
            .run_command(doc! {
                "update":"entries", "updates":[{"q":{"_id":1},"u":{"$set":{"version":version}}}],
                "writeConcern":{"w":"majority"}
            })
            .await
            .unwrap();
        admin.run_command(doc! {"fsync":1}).await.unwrap();
        match database.run_command(read_at(time)).await {
            Ok(_) => continue,
            Err(error) => {
                plain_error = Some(error);
                break;
            }
        }
    }

    let plain_error = plain_error.expect("pinned snapshot stayed readable after 90 newer writes");
    let mut resumed = client
        .start_session()
        .snapshot(true)
        .snapshot_time(time)
        .await
        .unwrap();
    let driver_error = entries
        .find_one(doc! {"_id":1})
        .session(&mut resumed)
        .await
        .expect_err("driver must refuse the same expired history");
    let kit_result = Snapshot::new(&database, time)
        .one("entries", doc! {"_id":1})
        .await;
    drop(resumed);
    database.drop().await.unwrap();

    for (path, error) in [
        ("plain command", plain_error),
        ("driver session", driver_error),
    ] {
        let ErrorKind::Command(command) = error.kind.as_ref() else {
            panic!("{path} returned a non-command error: {error}");
        };
        println!("{path}: {} {}", command.code, command.code_name);
        assert_eq!(command.code, 239, "{path}");
        assert_eq!(command.code_name, "SnapshotTooOld", "{path}");
    }
    assert_eq!(kit_result, Err(SnapshotReadError::Expired));
}
