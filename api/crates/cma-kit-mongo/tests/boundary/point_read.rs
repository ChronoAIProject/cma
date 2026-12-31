use cma_kit_mongo::{
    point_read::{next_byte_total, read_by_id, IdReadError},
    session::start_snapshot_transaction,
};
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client,
};
use std::time::Duration;

use super::topology_query::start_peer_with_hello;

#[tokio::test]
async fn id_read_preserves_session_bytes_and_bound() {
    let document = doc! {"x": 7_i64, "_id": "row"};
    let bytes = [
        29, 0, 0, 0, 18, b'x', 0, 7, 0, 0, 0, 0, 0, 0, 0, 2, b'_', b'i', b'd', 0, 4, 0, 0, 0, b'r',
        b'o', b'w', 0, 0,
    ];
    let found = doc! {"ok": 1, "cursor": {
        "id": 0_i64, "ns": "fixture.rows", "firstBatch": [document.clone()]
    }};
    let (address, mut commands, peer) = start_peer_with_hello(
        [
            found.clone(),
            doc! {"ok": 1, "cursor": {
                "id": 0_i64, "ns": "fixture.rows", "firstBatch": []
            }},
            found,
            doc! {"ok": 0, "code": 2, "errmsg": "fixture refusal"},
            doc! {"ok": 1},
        ],
        doc! {"logicalSessionTimeoutMinutes": 30},
    )
    .await;
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let client = Client::with_options(options).unwrap();
    let collection = client.database("fixture").collection::<Document>("rows");
    let mut session = client.start_session().await.unwrap();
    let session_id = session.id().clone();
    start_snapshot_transaction(&mut session).await.unwrap();

    let present = read_by_id(&collection, "row", &mut session, 3, 32)
        .await
        .unwrap();
    assert_eq!(present.document, Some(document));
    assert_eq!(present.bytes, bytes);
    assert_eq!(present.total_bytes, 32);
    let absent = read_by_id(&collection, "absent", &mut session, 32, 32)
        .await
        .unwrap();
    assert_eq!(absent.document, None);
    assert!(absent.bytes.is_empty());
    assert_eq!(absent.total_bytes, 32);
    assert_eq!(
        read_by_id(&collection, "row", &mut session, 4, 32)
            .await
            .unwrap_err(),
        IdReadError::ByteLimit
    );
    assert_eq!(
        read_by_id(&collection, "refused", &mut session, 4, 32)
            .await
            .unwrap_err(),
        IdReadError::Unavailable
    );
    assert_eq!(next_byte_total(33, 0, 32), None);
    assert_eq!(next_byte_total(usize::MAX, 1, usize::MAX), None);

    session.abort_transaction().await.unwrap();
    let mut txn_number = None;
    for (index, id) in ["row", "absent", "row", "refused"].into_iter().enumerate() {
        let command = commands.try_recv().unwrap();
        assert_eq!(command.get_str("$db").unwrap(), "fixture");
        assert_eq!(command.keys().next().unwrap(), "find");
        assert_eq!(command.get_str("find").unwrap(), "rows");
        assert_eq!(command.get_document("filter").unwrap(), &doc! {"_id": id});
        assert_eq!(command.get_str("hint").unwrap(), "_id_");
        assert_eq!(command.get_bool("singleBatch").ok(), Some(true));
        assert_eq!(bson_integer(&command, "limit"), 1);
        assert_eq!(bson_integer(&command, "maxTimeMS"), 5000);
        assert_eq!(command.get_document("lsid").unwrap(), &session_id);
        let number = command.get_i64("txnNumber").unwrap();
        assert_eq!(*txn_number.get_or_insert(number), number);
        assert!(!command.get_bool("autocommit").unwrap());
        assert_eq!(
            command.get_bool("startTransaction").ok(),
            (index == 0).then_some(true)
        );
        assert_eq!(
            command.get_document("readConcern").ok(),
            (index == 0).then(|| doc! {"level": "snapshot"}).as_ref()
        );
    }
    let abort = commands.try_recv().unwrap();
    assert_eq!(abort.keys().next().unwrap(), "abortTransaction");
    assert_eq!(abort.get_document("lsid").unwrap(), &session_id);
    assert_eq!(abort.get_i64("txnNumber").ok(), txn_number);
    assert!(commands.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

fn bson_integer(document: &Document, key: &str) -> i64 {
    document
        .get_i64(key)
        .or_else(|_| document.get_i32(key).map(i64::from))
        .unwrap()
}
