use super::topology_query::start_peer;
use cma_kit_mongo::index_build::{command, created};
use mongodb::{
    bson::{doc, Bson, Document},
    options::ClientOptions,
    Client,
};
use std::time::Duration;

#[tokio::test]
async fn index_build_preserves_command_shape_and_timeout_limits() {
    let definition = doc! {
        "key": {"score": -1_i32, "_id": 1_i32},
        "name": "score_page",
        "partialFilterExpression": {"ready": true},
    };
    let reply = doc! {"ok": 1, "numIndexesBefore": 2_i32, "numIndexesAfter": 3_i32};
    let (address, mut observed, peer) = start_peer([reply.clone()]).await;
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let database = Client::with_options(options)
        .unwrap()
        .database("index_build_fixture");
    for seconds in [2_147_484, u64::MAX] {
        assert_eq!(
            command("records", definition.clone(), seconds, "fixture-v1"),
            Err("Query index timeout is too large")
        );
    }
    assert!(observed.try_recv().is_err());
    let request = command("records", definition.clone(), 2_147_483, "fixture-v1").unwrap();
    assert_eq!(database.run_command(request).await.unwrap(), reply);
    let mut sent = observed.try_recv().unwrap();
    for field in ["$readPreference", "lsid"] {
        sent.remove(field);
    }
    let expected = doc! {
        "createIndexes": "records",
        "indexes": [definition.clone()],
        "maxTimeMS": 2_147_483_000_i32,
        "writeConcern": {"w": "majority", "wtimeout": 2_147_483_000_i32},
        "comment": "fixture-v1",
        "$db": "index_build_fixture",
    };
    assert_eq!(
        sent.keys().next().map(String::as_str),
        Some("createIndexes")
    );
    assert_eq!(sent, expected);
    let immediate = command("records", definition, 0, "fixture-v1").unwrap();
    assert_eq!(immediate.get_i32("maxTimeMS").unwrap(), 0);
    assert_eq!(
        immediate
            .get_document("writeConcern")
            .unwrap()
            .get_i32("wtimeout")
            .unwrap(),
        0
    );
    assert!(observed.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

#[test]
fn index_build_reply_requires_acknowledgment_and_exact_counts() {
    let uncertain = Err("Query index acknowledgement uncertain; inspect and resume");
    let malformed = Err("index metadata number malformed");
    let inconsistent = Err("Query index result count inconsistent");
    for (reply, expected) in [
        (doc! {"writeConcernError": Bson::Null}, uncertain),
        (
            doc! {"writeConcernError": {}, "numIndexesBefore": 3, "numIndexesAfter": 4},
            uncertain,
        ),
        (Document::new(), malformed),
        (doc! {"numIndexesBefore": -1}, malformed),
        (
            doc! {"numIndexesBefore": 3.0, "numIndexesAfter": 4},
            malformed,
        ),
        (
            doc! {"numIndexesBefore": 3, "numIndexesAfter": "4"},
            malformed,
        ),
        (
            doc! {"numIndexesBefore": -1, "numIndexesAfter": 0},
            inconsistent,
        ),
        (
            doc! {"numIndexesBefore": 3, "numIndexesAfter": 2},
            inconsistent,
        ),
        (
            doc! {"numIndexesBefore": 3, "numIndexesAfter": 5},
            inconsistent,
        ),
        (
            doc! {"numIndexesBefore": 3_i32, "numIndexesAfter": 3_i64},
            Ok(false),
        ),
        (
            doc! {"numIndexesBefore": 3_i64, "numIndexesAfter": 4_i32},
            Ok(true),
        ),
        (
            doc! {"numIndexesBefore": 0, "numIndexesAfter": 0},
            Ok(false),
        ),
        (
            doc! {"numIndexesBefore": i64::MAX - 1, "numIndexesAfter": i64::MAX},
            Ok(true),
        ),
        (
            doc! {"numIndexesBefore": i64::MAX, "numIndexesAfter": i64::MAX},
            inconsistent,
        ),
    ] {
        assert_eq!(created(&reply), expected, "{reply:?}");
    }
}
