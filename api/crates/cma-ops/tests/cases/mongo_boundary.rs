use cma_ops::ledger_indexes::{read, AuthorityUnavailable};
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client,
};
use std::{collections::VecDeque, io, net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, Mutex},
    task::JoinSet,
};

#[tokio::test]
async fn index_read_kills_open_cursor_before_refusing_inventory() {
    let closed = doc! {"name": "complete", "key": {"at": 1}};
    let replies = [
        doc! {"ok": 1, "cursor": {"id": 81_i64, "firstBatch": [closed.clone()]}},
        doc! {"ok": 1, "cursorsKilled": [81_i64]},
        doc! {"ok": 1, "cursor": {"id": 0_i64, "firstBatch": [closed.clone()]}},
        doc! {"ok": 1, "cursor": {"id": 0_i64, "firstBatch": []}},
        doc! {"ok": 1, "cursor": {"id": 0_i64, "firstBatch": vec![closed.clone(); 64]}},
        doc! {"ok": 1, "cursor": {"id": 0_i64, "firstBatch": vec![closed.clone(); 65]}},
    ];
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let (observed, mut commands) = mpsc::unbounded_channel();
    let replies = Arc::new(Mutex::new(VecDeque::from(replies)));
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

    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    let database = Client::with_options(options).unwrap().database("fixture");
    for expected in [
        Err(AuthorityUnavailable),
        Ok(vec![closed.clone()]),
        Err(AuthorityUnavailable),
        Ok(vec![closed; 64]),
        Err(AuthorityUnavailable),
    ] {
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(5), read(&database, "ledger"))
                .await
                .unwrap(),
            expected
        );
    }
    let list = doc! {"listIndexes": "ledger", "cursor": {"batchSize": 64_i32}, "maxTimeMS": 2000_i32, "$db": "fixture"};
    for expected in [
        list.clone(),
        doc! {"killCursors": "ledger", "cursors": [81_i64], "maxTimeMS": 2000_i32, "$db": "fixture"},
        list.clone(),
        list.clone(),
        list.clone(),
        list,
    ] {
        let mut command = commands.try_recv().expect("recorded Mongo command");
        command.remove("$readPreference");
        command.remove("lsid");
        assert_eq!(command, expected);
    }
    assert!(commands.try_recv().is_err());
    peer.abort();
    assert!(peer.await.unwrap_err().is_cancelled());
}

// Use the same bounded loopback wire fixture as the kit-mongo query tests.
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
        assert_eq!(body[4], 0);
        let command = Document::from_reader(&body[5..]).unwrap();
        let reply = if command.get_str("$db").ok() == Some("admin")
            && command
                .keys()
                .next()
                .is_some_and(|name| name == "hello" || name.eq_ignore_ascii_case("ismaster"))
        {
            doc! {"ok": 1, "isWritablePrimary": true, "ismaster": true,
            "minWireVersion": 0, "maxWireVersion": 25,
            "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
            "maxWriteBatchSize": 100_000}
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
