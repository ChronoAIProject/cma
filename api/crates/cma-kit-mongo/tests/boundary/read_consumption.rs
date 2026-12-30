use cma_kit_mongo::read_consumption::{
    advance_and_measure, advance_session_and_measure, ReadConsumption, ReadDeltas,
};
use mongodb::{
    bson::{doc, Document},
    error::ErrorKind,
    options::ClientOptions,
    Client,
};
use std::time::Duration;

use super::topology_query::start_peer_with_hello;

#[test]
fn read_consumption_counts_partial_successful_and_saturated_reads() {
    let mut read = ReadConsumption::default();
    assert_eq!(
        read.deltas(),
        ReadDeltas {
            operations: 1,
            failures: 1,
            documents: 0,
            bytes: 0,
        },
    );
    read.document(11);
    read.document(0);
    read.document(7);
    assert_eq!(
        read.deltas(),
        ReadDeltas {
            operations: 1,
            failures: 1,
            documents: 3,
            bytes: 18,
        },
    );
    read.complete();
    read.complete();
    assert_eq!(
        read.deltas(),
        ReadDeltas {
            operations: 1,
            failures: 0,
            documents: 3,
            bytes: 18,
        },
    );

    let mut read = ReadConsumption {
        documents: u64::MAX,
        bytes: 14,
        completed: true,
    };
    read.document(7);
    assert_eq!(
        read.deltas(),
        ReadDeltas {
            operations: 1,
            failures: 0,
            documents: u64::MAX,
            bytes: 21,
        },
    );
    let mut read = ReadConsumption {
        documents: 12,
        bytes: u64::MAX - 1,
        completed: false,
    };
    read.document(5);
    assert_eq!(
        read.deltas(),
        ReadDeltas {
            operations: 1,
            failures: 1,
            documents: 13,
            bytes: u64::MAX,
        },
    );
}

#[tokio::test]
async fn cursor_measurement_preserves_batches_exhaustion_and_session_errors() {
    let (address, mut commands, peer) = start_peer_with_hello(
        [
            doc! {"ok":1, "cursor":{"id":27_i64,"ns":"fixture.rows","firstBatch":[{"x":1_i32}]}},
            doc! {"ok":1, "cursor":{"id":0_i64,"ns":"fixture.rows","nextBatch":[{"x":"λ"}]}},
            doc! {"ok":1, "cursor":{"id":33_i64,"ns":"fixture.rows","firstBatch":[{"x":2_i32}]}},
            doc! {"ok":0, "code":43_i32,"codeName":"CursorNotFound","errmsg":"fixture cursor expired"},
        ],
        doc! {"logicalSessionTimeoutMinutes":30},
    )
    .await;
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    options.retry_reads = Some(false);
    let client = Client::with_options(options).unwrap();
    let rows = client.database("fixture").collection::<Document>("rows");

    let mut ordinary = rows.find(doc! {}).batch_size(1).await.unwrap();
    assert_eq!(advance_and_measure(&mut ordinary).await.unwrap(), Some(12));
    assert_eq!(ordinary.deserialize_current().unwrap(), doc! {"x":1_i32});
    assert_eq!(advance_and_measure(&mut ordinary).await.unwrap(), Some(15));
    assert_eq!(ordinary.deserialize_current().unwrap(), doc! {"x":"λ"});
    assert_eq!(advance_and_measure(&mut ordinary).await.unwrap(), None);

    let mut session = client.start_session().await.unwrap();
    let session_id = session.id().clone();
    let mut scoped = rows
        .clone_with_type::<u64>()
        .find(doc! {})
        .batch_size(1)
        .session(&mut session)
        .await
        .unwrap();
    assert_eq!(
        advance_session_and_measure(&mut scoped, &mut session)
            .await
            .unwrap(),
        Some(12),
    );
    assert!(scoped.deserialize_current().is_err());
    let error = advance_session_and_measure(&mut scoped, &mut session)
        .await
        .unwrap_err();
    let ErrorKind::Command(error) = error.kind.as_ref() else {
        panic!("getMore did not preserve the command error");
    };
    assert_eq!(error.code, 43);
    assert_eq!(error.message, "fixture cursor expired");

    let ordinary_find = commands.try_recv().unwrap();
    let ordinary_more = commands.try_recv().unwrap();
    let session_find = commands.try_recv().unwrap();
    let session_more = commands.try_recv().unwrap();
    assert_eq!(ordinary_find.get_str("find").unwrap(), "rows");
    assert_eq!(ordinary_more.get_i64("getMore").unwrap(), 27);
    assert_eq!(session_find.get_str("find").unwrap(), "rows");
    assert_eq!(session_find.get_document("lsid").unwrap(), &session_id);
    assert_eq!(session_more.get_i64("getMore").unwrap(), 33);
    assert_eq!(session_more.get_document("lsid").unwrap(), &session_id);
    assert!(commands.try_recv().is_err());

    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}
