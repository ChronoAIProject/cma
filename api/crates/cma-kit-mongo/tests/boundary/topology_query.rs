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

pub(super) async fn start_peer(
    replies: impl IntoIterator<Item = Document>,
) -> (
    SocketAddr,
    mpsc::UnboundedReceiver<Document>,
    tokio::task::JoinHandle<()>,
) {
    start_peer_with_hello(replies, Document::new()).await
}

pub(super) async fn start_peer_with_hello(
    replies: impl IntoIterator<Item = Document>,
    hello_fields: Document,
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
                    connections.spawn(serve(socket, observed.clone(), replies.clone(), hello_fields.clone()));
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
async fn index_inventory_observes_before_decoding() {
    use cma_kit_mongo::index_inventory::{strict_pending, strict_pending_if_present};
    let reply = doc! {
        "ok": 1, "cursor": {"id": 0_i64, "firstBatch": [{"name": "_id_", "key": {"_id": 1}}]},
        "observation": "original",
    };
    let malformed = doc! {
        "ok": 1, "cursor": {"id": 1_i64}, "observation": "must be seen before decoding",
    };
    let absent = doc! {
        "ok": 0, "code": 26_i32, "codeName": "NamespaceNotFound", "errmsg": "missing",
    };
    let (address, mut commands, peer) =
        start_peer([reply, malformed, absent.clone(), absent]).await;
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let database = Client::with_options(options)
        .unwrap()
        .database("catalog_fixture");
    let desired = doc! {"name": "by_name", "key": {"name": 1}};
    let mut observations = Vec::new();
    let planned = strict_pending_if_present(&database, "example", &desired, |response| {
        observations.push(response.get_str("observation").unwrap().to_owned());
        Ok(())
    })
    .await;
    assert_eq!(planned, Ok(Some(vec![desired.clone()])));
    let refused = strict_pending_if_present(&database, "example", &desired, |response| {
        observations.push(response.get_str("observation").unwrap().to_owned());
        Err("catalog budget refused")
    })
    .await;
    assert_eq!(refused, Err("catalog budget refused"));
    let absent = strict_pending_if_present(&database, "example", &desired, |_| {
        panic!("absence has no document to observe")
    })
    .await;
    assert_eq!(absent, Ok(None));
    let required = strict_pending(&database, "example", &desired, |_| {
        panic!("absence has no document to observe")
    })
    .await;
    assert_eq!(required, Err("Query index inventory unavailable"));
    assert_eq!(observations, ["original", "must be seen before decoding"]);
    for _ in 0..4 {
        let command = commands
            .try_recv()
            .expect("each request sends one inventory read");
        assert_eq!(command.get_str("listIndexes").unwrap(), "example");
        assert_eq!(command.get_str("$db").unwrap(), "catalog_fixture");
        assert_eq!(command.get_i32("maxTimeMS").unwrap(), 5000);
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
    hello_fields: Document,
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
        let mut sections = &body[5..];
        let mut command = Document::from_reader(&mut sections).unwrap();
        while !sections.is_empty() {
            assert_eq!(sections[0], 1, "expected a document sequence");
            let length = i32::from_le_bytes(sections[1..5].try_into().unwrap()) as usize;
            let (section, remaining) = sections[5..].split_at(length - 4);
            let identifier = section.iter().position(|byte| *byte == 0).unwrap();
            let key = std::str::from_utf8(&section[..identifier]).unwrap();
            let mut documents = &section[identifier + 1..];
            let mut sequence = Vec::new();
            while !documents.is_empty() {
                sequence.push(Document::from_reader(&mut documents).unwrap());
            }
            command.insert(key, sequence);
            sections = remaining;
        }
        let reply = if command.get_str("$db").ok() == Some("admin")
            && command
                .keys()
                .next()
                .is_some_and(|name| name == "hello" || name.eq_ignore_ascii_case("ismaster"))
        {
            let mut handshake = doc! {
                "ok": 1, "isWritablePrimary": true, "ismaster": true,
                "minWireVersion": 0, "maxWireVersion": 25,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000,
            };
            handshake.extend(hello_fields.clone());
            handshake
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
