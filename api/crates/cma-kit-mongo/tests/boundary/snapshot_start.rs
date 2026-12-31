use cma_kit_mongo::session::start_snapshot_transaction;
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client,
};
use std::time::Duration;

use super::topology_query::start_peer_with_hello;

#[tokio::test]
async fn a_snapshot_transaction_reads_a_snapshot_and_commits_by_majority() {
    let (address, mut commands, peer) = start_peer_with_hello(
        [doc! {"ok": 1, "n": 1_i32}, doc! {"ok": 1}],
        doc! {"logicalSessionTimeoutMinutes": 30},
    )
    .await;
    // The client asks for weaker concerns, so the transaction has to bring its own.
    let uri = format!("mongodb://{address}/?directConnection=true&readConcernLevel=local&w=1");
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let client = Client::with_options(options).unwrap();
    let mut session = client.start_session().await.unwrap();

    start_snapshot_transaction(&mut session).await.unwrap();
    let rows = client.database("fixture").collection::<Document>("rows");
    let row = doc! {"_id": "row"};
    rows.insert_one(row).session(&mut session).await.unwrap();
    session.commit_transaction().await.unwrap();

    let first = commands.try_recv().unwrap();
    assert_eq!(first.keys().next().unwrap(), "insert");
    assert!(first.get_bool("startTransaction").unwrap());
    let snapshot = doc! {"level": "snapshot"};
    assert_eq!(first.get_document("readConcern").unwrap(), &snapshot);
    let commit = commands.try_recv().unwrap();
    assert_eq!(commit.keys().next().unwrap(), "commitTransaction");
    let majority = doc! {"w": "majority"};
    assert_eq!(commit.get_document("writeConcern").unwrap(), &majority);
    assert!(commands.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}
