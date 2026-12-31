use cma_kit_mongo::{
    checkpoints::{
        checkpoint_action, checkpoint_complete, checkpoint_counts_valid, CheckpointAction,
    },
    snapshot_read::{Snapshot, SnapshotReadError},
};
use mongodb::{
    bson::{doc, Bson, Document, Timestamp},
    options::ClientOptions,
    Client, Database,
};
use std::{net::SocketAddr, time::Duration};

use super::topology_query::start_peer;

const TIME: Timestamp = Timestamp {
    time: 19,
    increment: 4,
};

#[test]
fn checkpoint_revision_distinguishes_retry_conflict_and_finished() {
    assert_eq!(checkpoint_action(9, 8, false), CheckpointAction::Reuse);
    assert_eq!(checkpoint_action(8, 8, false), CheckpointAction::Advance);
    assert_eq!(checkpoint_action(8, 9, false), CheckpointAction::Conflict);
    assert_eq!(checkpoint_action(8, 9, true), CheckpointAction::Reuse);
}

#[test]
fn checkpoint_totals_require_nonnegative_exact_counts() {
    assert!(checkpoint_counts_valid(&[3, 4, 0, 1, 2], 10));
    assert!(checkpoint_counts_valid(&[0, i64::MAX, 0, 0], i64::MAX));
    assert!(checkpoint_counts_valid(&[], 0));
    assert!(!checkpoint_counts_valid(&[], -1));
    assert!(!checkpoint_counts_valid(&[3, 4], 8));
    assert!(!checkpoint_counts_valid(&[2, -1], 1));
    assert!(!checkpoint_counts_valid(&[i64::MAX, 1], i64::MIN));
}

#[test]
fn checkpoint_completion_requires_every_condition() {
    assert!(checkpoint_complete(true, 0, 0, 0, None));
    assert!(checkpoint_complete(true, 0, 0, 0, Some(true)));
    assert!(!checkpoint_complete(true, 0, 0, 0, Some(false)));
    assert!(!checkpoint_complete(false, 0, 0, 0, Some(true)));
    assert!(!checkpoint_complete(true, 1, 0, 0, None));
    assert!(!checkpoint_complete(true, 0, 1, 0, None));
    assert!(!checkpoint_complete(true, 0, 0, 1, None));
}

async fn database(address: SocketAddr) -> Database {
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    Client::with_options(options).unwrap().database("fixture")
}

fn reply(cursor_id: Bson, batch: Vec<Bson>) -> Document {
    doc! {"ok":1,"cursor":{"id":cursor_id,"ns":"fixture.rows","firstBatch":batch}}
}

#[tokio::test]
async fn snapshot_page_pins_time_and_preserves_opaque_cursor() {
    let first = doc! {"_id":18_i64,"state":"ready"};
    let next = doc! {"_id":"retained","state":"ready"};
    let (address, mut commands, peer) = start_peer([
        reply(0_i64.into(), vec![first.clone().into()]),
        reply(0_i64.into(), vec![next.clone().into()]),
    ])
    .await;
    let database = database(address).await;
    let snapshot = Snapshot::new(&database, TIME);
    let filter = doc! {"state":"ready"};
    let bound = doc! {"_id":18_i64};

    assert_eq!(
        snapshot.page("rows", filter.clone(), None, 1).await,
        Ok(vec![first])
    );
    assert_eq!(
        snapshot.page("rows", filter.clone(), Some(&bound), 1).await,
        Ok(vec![next])
    );
    let mut expected = doc! {
        "find":"rows","filter":filter,"limit":1_i64,"batchSize":1_i64,
        "singleBatch":true,"maxTimeMS":5000_i64,
        "readConcern":{"level":"snapshot","atClusterTime":TIME},
        "sort":{"_id":1},"hint":{"_id":1},
    };
    for cursor in [None, Some(bound)] {
        if let Some(cursor) = cursor {
            expected.insert("min", cursor);
            expected.insert("skip", 1_i64);
        }
        let mut command = commands.try_recv().unwrap();
        assert_eq!(command.remove("$db"), Some("fixture".into()));
        command.remove("$readPreference");
        assert_eq!(
            mongodb::bson::serialize_to_vec(&command).unwrap(),
            mongodb::bson::serialize_to_vec(&expected).unwrap(),
        );
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
}

#[tokio::test]
async fn snapshot_batch_checks_cursor_shape_bound_and_documents() {
    let first = doc! {"_id":"first"};
    let next = doc! {"_id":"second"};
    let (address, mut commands, peer) = start_peer([
        reply(0_i64.into(), vec![]),
        reply(0_i64.into(), vec![first.clone().into()]),
        reply(
            0_i64.into(),
            vec![first.clone().into(), next.clone().into()],
        ),
        reply(1_i64.into(), vec![]),
        reply(0_i32.into(), vec![]),
        doc! {"ok":1,"cursor":{"id":0_i64,"firstBatch":true}},
        reply(0_i64.into(), vec![first.clone().into(), false.into()]),
        reply(
            0_i64.into(),
            vec![first.clone().into(), next.clone().into()],
        ),
    ])
    .await;
    let database = database(address).await;
    let snapshot = Snapshot::new(&database, TIME);

    assert_eq!(snapshot.one("rows", doc! {}).await, Ok(None));
    assert_eq!(snapshot.one("rows", doc! {}).await, Ok(Some(first.clone())));
    assert_eq!(
        snapshot.find("rows", doc! {}, 2).await,
        Ok(vec![first, next])
    );
    for limit in [2, 2, 2, 2, 1] {
        assert_eq!(
            snapshot.find("rows", doc! {}, limit).await,
            Err(SnapshotReadError::InvalidReply)
        );
    }
    for limit in [1, 1, 2, 2, 2, 2, 2, 1] {
        let command = commands.try_recv().unwrap();
        assert_eq!(command.get_str("find").unwrap(), "rows");
        assert_eq!(command.get_i64("limit").unwrap(), limit);
        assert_eq!(command.get_i64("batchSize").unwrap(), limit);
        assert!(command.get_bool("singleBatch").unwrap());
        assert_eq!(command.get_i64("maxTimeMS").unwrap(), 5000);
        assert_eq!(
            command.get_document("readConcern").unwrap(),
            &doc! {
                "level":"snapshot","atClusterTime":TIME
            }
        );
        assert!(command.get("min").is_none());
        assert!(command.get("skip").is_none());
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
}

#[tokio::test]
async fn snapshot_expiry_uses_only_the_command_code() {
    let (address, mut commands, peer) = start_peer([
        doc! {"ok":0,"code":239,"codeName":"SnapshotTooOld","errmsg":"fixture expiry"},
        doc! {"ok":0,"code":246,"codeName":"SnapshotUnavailable","errmsg":"fixture refusal"},
        doc! {"ok":0,"code":286,"codeName":"ChangeStreamHistoryLost","errmsg":"fixture refusal"},
    ])
    .await;
    let database = database(address).await;
    let snapshot = Snapshot::new(&database, TIME);
    for expected in [
        SnapshotReadError::Expired,
        SnapshotReadError::Unavailable,
        SnapshotReadError::Unavailable,
    ] {
        assert_eq!(snapshot.find("rows", doc! {}, 2).await, Err(expected));
        assert_eq!(
            commands.try_recv().unwrap().get_str("find").unwrap(),
            "rows"
        );
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
}
