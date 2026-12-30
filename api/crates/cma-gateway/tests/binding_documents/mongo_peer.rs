//! Loopback command recorder for the locked MongoDB driver.

use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client,
};
use std::{collections::VecDeque, io, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, Mutex},
    task::{JoinHandle, JoinSet},
};

pub(super) fn find_reply(collection: &str, row: Option<Document>) -> Document {
    let first_batch: Vec<_> = row.into_iter().collect();
    doc! {
        "ok": 1,
        "cursor": {
            "id": 0_i64,
            "ns": format!("retry_fixture.{collection}"),
            "firstBatch": first_batch,
        },
    }
}

pub(super) async fn start(
    replies: impl IntoIterator<Item = Document>,
) -> (Client, mpsc::UnboundedReceiver<Document>, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (observed, commands) = mpsc::unbounded_channel();
    let replies = Arc::new(Mutex::new(replies.into_iter().collect()));
    let peer = tokio::spawn(async move {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                socket = listener.accept() => {
                    connections.spawn(serve(socket.unwrap().0, observed.clone(), replies.clone()));
                }
                Some(result) = connections.join_next() => {
                    result.unwrap().unwrap();
                }
            }
        }
    });
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(3));
    options.retry_reads = Some(false);
    (Client::with_options(options).unwrap(), commands, peer)
}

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
        let reply = if command.get_str("$db").ok() == Some("admin") {
            doc! {
                "ok": 1, "isWritablePrimary": true, "ismaster": true,
                "minWireVersion": 0, "maxWireVersion": 25,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000, "logicalSessionTimeoutMinutes": 30,
            }
        } else {
            observed.send(command).unwrap();
            replies.lock().await.pop_front().expect("unexpected lookup")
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
