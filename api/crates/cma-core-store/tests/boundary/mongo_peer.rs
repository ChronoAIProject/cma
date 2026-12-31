//! An in-process MongoDB peer. It records each command and answers from a fixed list.
use std::{
    collections::VecDeque,
    io,
    net::Ipv4Addr,
    sync::{Arc, Mutex},
    time::Duration,
};

use mongodb::{
    bson::{doc, Bson, Document},
    options::ClientOptions,
    Client,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const OP_MSG: i32 = 2013;

#[derive(Default)]
struct Script {
    replies: VecDeque<Document>,
    commands: Vec<Document>,
}

pub(super) struct Peer {
    pub(super) client: Client,
    script: Arc<Mutex<Script>>,
}

impl Peer {
    pub(super) async fn start(replies: impl IntoIterator<Item = Document>) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let script = Arc::new(Mutex::new(Script {
            replies: replies.into_iter().collect(),
            ..Script::default()
        }));
        let shared = script.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, shared.clone()));
            }
        });
        let mut options =
            ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
                .await
                .unwrap();
        options.server_selection_timeout = Some(Duration::from_secs(5));
        options.retry_reads = Some(false);
        options.retry_writes = Some(false);
        Self {
            client: Client::with_options(options).unwrap(),
            script,
        }
    }

    /// Take the commands received since the last call. Every planned reply must have been used.
    pub(super) fn commands(&self) -> Vec<Document> {
        let mut script = self.script.lock().unwrap();
        assert!(script.replies.is_empty(), "a planned reply was not used");
        std::mem::take(&mut script.commands)
    }

    pub(super) fn plan(&self, replies: impl IntoIterator<Item = Document>) {
        self.script.lock().unwrap().replies.extend(replies);
    }
}

/// The single batch of a finished cursor.
pub(super) fn batch(collection: &str, rows: impl IntoIterator<Item = Document>) -> Document {
    let rows = rows.into_iter().map(Bson::Document).collect::<Vec<_>>();
    doc! {"ok": 1, "cursor": {"id": 0_i64, "ns": format!("peer.{collection}"), "firstBatch": rows}}
}

async fn serve(mut socket: TcpStream, script: Arc<Mutex<Script>>) -> io::Result<()> {
    loop {
        let mut header = [0_u8; 16];
        if socket.read_exact(&mut header).await.is_err() {
            return Ok(());
        }
        let length = i32::from_le_bytes(header[..4].try_into().unwrap());
        assert!((21..1_048_576).contains(&length));
        assert_eq!(i32::from_le_bytes(header[12..].try_into().unwrap()), OP_MSG);
        let mut body = vec![0; length as usize - header.len()];
        socket.read_exact(&mut body).await?;
        let command = command(&body[4..]);
        let handshake = command
            .keys()
            .next()
            .is_some_and(|name| name == "hello" || name.eq_ignore_ascii_case("ismaster"));
        let reply = if handshake {
            doc! {
                "ok": 1, "isWritablePrimary": true, "ismaster": true, "setName": "peer",
                "minWireVersion": 0, "maxWireVersion": 25, "logicalSessionTimeoutMinutes": 30,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000, "hosts": ["localhost:1"], "me": "localhost:1",
            }
        } else if command.contains_key("endSessions") {
            doc! {"ok": 1}
        } else {
            let mut script = script.lock().unwrap();
            let reply = script.replies.pop_front();
            script.commands.push(command);
            reply.unwrap_or(doc! {"ok": 0, "code": 8241_i32, "errmsg": "no reply is planned"})
        };
        let reply = reply.to_vec().unwrap();
        let mut message = Vec::new();
        message.extend_from_slice(&(21 + reply.len() as i32).to_le_bytes());
        message.extend_from_slice(&1_i32.to_le_bytes());
        message.extend_from_slice(&header[4..8]);
        message.extend_from_slice(&OP_MSG.to_le_bytes());
        message.extend_from_slice(&[0; 5]);
        message.extend_from_slice(&reply);
        socket.write_all(&message).await?;
    }
}

// A body section holds the command. A sequence section holds the rows of one of its arrays.
fn command(mut sections: &[u8]) -> Document {
    let size = |bytes: &[u8]| i32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    let mut command = Document::new();
    let mut arrays = Vec::new();
    while let Some((kind, rest)) = sections.split_first() {
        let (section, next) = rest.split_at(size(rest));
        match kind {
            0 => command = Document::from_reader(section).unwrap(),
            1 => {
                let end = section[4..].iter().position(|byte| *byte == 0).unwrap() + 4;
                let name = String::from_utf8(section[4..end].to_vec()).unwrap();
                let (mut rows, mut values) = (&section[end + 1..], Vec::new());
                while !rows.is_empty() {
                    let (row, tail) = rows.split_at(size(rows));
                    values.push(Bson::Document(Document::from_reader(row).unwrap()));
                    rows = tail;
                }
                arrays.push((name, values));
            }
            other => panic!("unexpected message section {other}"),
        }
        sections = next;
    }
    command.extend(arrays.into_iter().map(|(name, rows)| (name, rows.into())));
    command
}
