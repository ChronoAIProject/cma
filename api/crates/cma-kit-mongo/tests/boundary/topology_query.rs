use std::{
    collections::VecDeque,
    future::Future,
    io,
    net::{Ipv4Addr, SocketAddr},
    pin::Pin,
    sync::Arc,
    time::Duration,
};

use cma_kit_mongo::topology::{
    require_transaction_topology, require_transaction_topology_with_standalone_message,
    TopologyError,
};
use mongodb::{
    bson::{doc, Document},
    error::ErrorKind,
    options::ClientOptions,
    Client,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, Mutex},
    task::JoinSet,
    time::timeout,
};

#[tokio::test]
async fn topology_query_preserves_command_and_result() {
    let command_failure = doc! {
        "ok": 0, "code": 8241_i32, "codeName": "SyntheticCommandFailure",
        "errmsg": " Synthetic query refusal β ", "errorLabels": ["SyntheticReplyLabel"],
        "setName": "fixture", "maxWireVersion": 13_i32,
    };
    let (address, mut commands, peer) = start_peer([
        doc! { "ok": 1, "setName": "fixture", "maxWireVersion": 13_i32 },
        doc! { "ok": 1, "msg": "isdbgrid", "maxWireVersion": 13_i64 },
        doc! { "ok": 1, "setName": "fixture", "maxWireVersion": i64::MAX },
        doc! { "ok": 1, "maxWireVersion": "unusable" },
        doc! { "ok": 1, "msg": " IsDbGrid ", "maxWireVersion": 13_i64 },
        doc! { "ok": 1, "setName": "" },
        doc! { "ok": 1, "setName": "fixture", "maxWireVersion": 12_i32 },
        doc! { "ok": 1, "msg": "isdbgrid", "maxWireVersion": i64::MIN },
        doc! { "ok": 1, "maxWireVersion": 13_i32 },
        command_failure.clone(),
        command_failure,
    ])
    .await;

    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.default_database = Some("other_fixture".into());
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let client = Client::with_options(options).unwrap();
    let database = client.database("topology_fixture");
    drop(require_transaction_topology(&database));
    for expected in [
        Ok(()),
        Ok(()),
        Ok(()),
        Err("transactions require a replica set or mongos"),
        Err("transactions require a replica set or mongos"),
        Err("MongoDB did not report a usable maxWireVersion"),
        Err("snapshot reads require MongoDB 5.0 or later (maxWireVersion >= 13); server reported 12"),
        Err(concat!(
            "snapshot reads require MongoDB 5.0 or later (maxWireVersion >= 13); ",
            "server reported -9223372036854775808"
        )),
    ] {
        let actual = timeout(
            Duration::from_secs(5),
            require_transaction_topology(&database),
        )
        .await
        .expect("topology query timed out");
        match actual {
            Ok(()) => assert_eq!(expected, Ok(())),
            Err(TopologyError::Unsupported(detail)) => assert_eq!(expected, Err(detail.as_str())),
            Err(TopologyError::Query(error)) => panic!("unexpected query error: {error}"),
        }
        assert_hello(commands.try_recv().expect("expected an explicit hello"));
        assert!(commands.try_recv().is_err());
    }
    match timeout(
        Duration::from_secs(5),
        require_transaction_topology_with_standalone_message(
            &database,
            "fixture requires replication",
        ),
    )
    .await
    .expect("topology query timed out")
    {
        Err(TopologyError::Unsupported(detail)) => {
            assert_eq!(detail, "fixture requires replication")
        }
        _ => panic!("expected the caller's standalone diagnostic"),
    }
    assert_hello(commands.try_recv().expect("expected an explicit hello"));
    assert!(commands.try_recv().is_err());

    let driver_error = timeout(Duration::from_secs(5), async {
        database.run_command(doc! { "hello": 1_i32 }).await
    })
    .await
    .expect("topology query timed out")
    .expect_err("the driver must refuse ok:0 even with usable topology fields");
    assert_hello(
        commands
            .try_recv()
            .expect("expected a driver reference hello"),
    );

    let query: Pin<Box<dyn Future<Output = Result<(), TopologyError>> + Send + '_>> =
        Box::pin(require_transaction_topology(&database));
    match timeout(Duration::from_secs(5), query)
        .await
        .expect("topology query timed out")
    {
        Err(TopologyError::Query(error)) => {
            assert!(error.contains_label("SyntheticReplyLabel"));
            assert_eq!(error.to_string(), driver_error.to_string());
            let ErrorKind::Command(command) = error.kind.as_ref() else {
                panic!("expected the original driver command error");
            };
            assert_eq!(command.code, 8241);
            assert_eq!(command.code_name, "SyntheticCommandFailure");
            assert_eq!(command.message, " Synthetic query refusal β ");
        }
        _ => panic!("expected the public Query variant"),
    }
    assert_hello(commands.try_recv().expect("expected an explicit hello"));
    assert!(commands.try_recv().is_err());

    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

async fn start_peer(
    replies: impl IntoIterator<Item = Document>,
) -> (
    SocketAddr,
    mpsc::UnboundedReceiver<Document>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let (observed, commands) = mpsc::unbounded_channel();
    let replies = Arc::new(Mutex::new(replies.into_iter().collect()));
    let peer = tokio::spawn(async move {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    let (socket, _) = accepted.unwrap();
                    connections.spawn(serve(socket, observed.clone(), replies.clone()));
                }
                Some(result) = connections.join_next() => result.unwrap().unwrap(),
            }
        }
    });
    (address, commands, peer)
}

#[tokio::test]
async fn index_inventory_preserves_command_and_missing_namespace() {
    use cma_kit_mongo::index_inventory::read_if_present;

    let known = doc! {
        "ok": 1,
        "cursor": {"id": 0_i64, "firstBatch": [{"name": "fixture_index", "key": {"at": -1_i32}}]},
    };
    let (address, mut commands, peer) = start_peer([
        known.clone(),
        doc! {"ok": 0, "code": 26_i32, "codeName": "NamespaceNotFound", "errmsg": "missing"},
        doc! {"ok": 0, "code": 27_i32, "codeName": "IndexNotFound", "errmsg": "other refusal"},
    ])
    .await;
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let database = Client::with_options(options)
        .unwrap()
        .database("catalog_fixture");
    for expected in [
        Ok(Some(known)),
        Ok(None),
        Err("Query index inventory unavailable"),
    ] {
        assert_eq!(read_if_present(&database, "example").await, expected);
        let mut command = commands
            .try_recv()
            .expect("expected an index inventory query");
        for field in ["$readPreference", "lsid"] {
            command.remove(field);
        }
        assert_eq!(
            command,
            doc! {
                "listIndexes": "example",
                "cursor": {"batchSize": 64_i32},
                "maxTimeMS": 5000_i32,
                "$db": "catalog_fixture",
            }
        );
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn snapshot_lookup_preserves_the_requested_operation_time() {
    use cma_kit_mongo::session::read_one_at;
    use mongodb::bson::Timestamp;

    let time = Timestamp {
        time: 41,
        increment: 7,
    };
    let document = doc! {"_id": "receipt", "value": 17_i32};
    let (address, mut commands, peer) = start_peer([
        doc! {
            "ok": 1,
            "cursor": {"id": 0_i64, "ns": "snapshot_fixture.receipts", "firstBatch": [document.clone()]},
        },
    ]).await;
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let client = Client::with_options(options).unwrap();
    let collection = client.database("snapshot_fixture").collection("receipts");
    let filter = doc! {"_id": "receipt"};
    assert_eq!(
        read_one_at(
            &client,
            &collection,
            time,
            filter.clone(),
            Duration::from_millis(73)
        )
        .await
        .unwrap(),
        Some(document),
    );
    let command = commands.try_recv().expect("expected a snapshot read");
    assert_eq!(command.get_str("find").unwrap(), "receipts");
    assert_eq!(command.get_str("$db").unwrap(), "snapshot_fixture");
    assert_eq!(command.get_document("filter").unwrap(), &filter);
    assert_eq!(
        command.get_document("readConcern").unwrap(),
        &doc! {"level": "snapshot", "atClusterTime": time}
    );
    assert!(matches!(
        command.get("maxTimeMS"),
        Some(mongodb::bson::Bson::Int64(73) | mongodb::bson::Bson::Int32(73))
    ));
    assert!(commands.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn snapshot_transaction_preserves_read_and_write_concerns() {
    use cma_kit_mongo::session::start_snapshot_transaction;

    let (address, mut commands, peer) = start_peer([
        doc! {"ok": 1, "cursor": {"id": 0_i64, "ns": "transaction_fixture.rows", "firstBatch": []}},
        doc! {"ok": 1},
    ])
    .await;
    let mut options = ClientOptions::parse(format!(
        "mongodb://{address}/?directConnection=true&replicaSet=fixture"
    ))
    .await
    .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let client = Client::with_options(options).unwrap();
    let collection = client
        .database("transaction_fixture")
        .collection::<Document>("rows");
    let mut session = client.start_session().await.unwrap();
    start_snapshot_transaction(&mut session).await.unwrap();
    assert!(commands.try_recv().is_err());
    assert!(collection
        .find_one(doc! {"_id": "fixture-row"})
        .session(&mut session)
        .await
        .unwrap()
        .is_none());
    session.commit_transaction().await.unwrap();

    let find = commands
        .try_recv()
        .expect("expected the first transaction read");
    assert_eq!(find.get_str("find").unwrap(), "rows");
    assert!(find.get_bool("startTransaction").unwrap());
    assert_eq!(
        find.get_document("readConcern").unwrap(),
        &doc! {"level": "snapshot"}
    );
    let commit = commands
        .try_recv()
        .expect("expected the transaction commit");
    assert_eq!(commit.get_i32("commitTransaction").unwrap(), 1);
    assert_eq!(
        commit.get_document("writeConcern").unwrap(),
        &doc! {"w": "majority"}
    );
    assert_eq!(
        find.get_document("lsid").unwrap(),
        commit.get_document("lsid").unwrap()
    );
    assert_eq!(
        find.get_i64("txnNumber").unwrap(),
        commit.get_i64("txnNumber").unwrap()
    );
    assert!(commands.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

#[tokio::test]
async fn readiness_ping_preserves_command_and_driver_refusal() {
    use cma_kit_mongo::client_options::{ping, readiness};

    let (address, mut commands, peer) = start_peer([
        doc! {"ok": 1},
        doc! {"ok": 0, "code": 8241_i32, "codeName": "FixtureUnavailable", "errmsg": "fixture unavailable"},
    ]).await;
    let mut options = readiness(
        &format!("mongodb://{address}/?directConnection=true"),
        "probe_fixture",
    )
    .await
    .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let database = Client::with_options(options)
        .unwrap()
        .default_database()
        .unwrap();
    ping(&database).await.unwrap();
    let error = ping(&database).await.unwrap_err();
    let ErrorKind::Command(error) = error.kind.as_ref() else {
        panic!("expected the command refusal");
    };
    assert_eq!(
        (error.code, error.message.as_str()),
        (8241, "fixture unavailable")
    );
    for _ in 0..2 {
        let mut command = commands.try_recv().expect("expected one ping per probe");
        command.remove("lsid");
        command.remove("$readPreference");
        assert_eq!(command, doc! {"ping": 1_i32, "$db": "probe_fixture"});
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

fn assert_hello(command: Document) {
    let fields = command
        .keys()
        .map(String::as_str)
        .filter(|field| !matches!(*field, "$db" | "$readPreference" | "lsid"))
        .collect::<Vec<_>>();
    assert_eq!(fields, ["hello"]);
    assert_eq!(command.get_i32("hello").unwrap(), 1);
    assert_eq!(command.get_str("$db").unwrap(), "topology_fixture");
}

// The handshake is separate from the explicit hello sent to the fixture database.
async fn serve(
    mut socket: TcpStream,
    observed: mpsc::UnboundedSender<Document>,
    replies: Arc<Mutex<VecDeque<Document>>>,
) -> io::Result<()> {
    const OP_MSG: i32 = 2013;
    loop {
        let mut header = [0_u8; 16];
        match socket.read_exact(&mut header).await {
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        }
        let length = i32::from_le_bytes(header[..4].try_into().unwrap());
        assert!((21..65_536).contains(&length));
        assert_eq!(i32::from_le_bytes(header[12..].try_into().unwrap()), OP_MSG);
        let mut body = vec![0; length as usize - header.len()];
        socket.read_exact(&mut body).await?;
        assert_eq!(body[4], 0, "expected a BSON document section");
        let command = Document::from_reader(&body[5..]).unwrap();
        let reply = if command.get_str("$db").ok() == Some("admin")
            && command
                .keys()
                .next()
                .is_some_and(|name| name == "hello" || name.eq_ignore_ascii_case("ismaster"))
        {
            doc! {
                "ok": 1, "isWritablePrimary": true, "ismaster": true, "setName": "fixture",
                "minWireVersion": 0, "maxWireVersion": 25,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000, "logicalSessionTimeoutMinutes": 30_i32,
            }
        } else if command.contains_key("endSessions") {
            doc! {"ok": 1}
        } else {
            observed.send(command).unwrap();
            replies
                .lock()
                .await
                .pop_front()
                .expect("unexpected extra command")
        };
        let bson = mongodb::bson::serialize_to_vec(&reply).unwrap();
        let mut message = Vec::new();
        message.extend_from_slice(&(21 + bson.len() as i32).to_le_bytes());
        message.extend_from_slice(&1_i32.to_le_bytes());
        message.extend_from_slice(&header[4..8]);
        message.extend_from_slice(&OP_MSG.to_le_bytes());
        message.extend_from_slice(&[0; 5]);
        message.extend_from_slice(&bson);
        socket.write_all(&message).await?;
    }
}
