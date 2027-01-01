//! A MongoDB server that answers from a script and records every command.

use mongodb::bson::{doc, Document, Timestamp};
use mongodb::{options::ClientOptions, Client};
use std::collections::{BTreeMap, VecDeque};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub(super) const DATABASE: &str = "played";

/// What the server answers next. A collection without a prepared answer has no rows.
#[derive(Default)]
pub(super) struct Script {
    /// The next answers to the first read of a transaction.
    pub starts: VecDeque<Document>,
    pub finds: BTreeMap<&'static str, VecDeque<Document>>,
    /// The collection whose updates match no row.
    pub unmatched: Option<&'static str>,
    /// The next answers to updates of every collection, before `unmatched` counts.
    pub updates: VecDeque<Document>,
    pub inserts: VecDeque<Document>,
    /// The next answers to removals. Without one, a removal finds its row.
    pub deletes: VecDeque<Document>,
    pub commits: VecDeque<Document>,
    /// A missing reply leaves the server command in flight.
    pub kills: VecDeque<Option<Document>>,
    /// The time that every answer carries.
    pub time: Option<Timestamp>,
    pub commands: Vec<Document>,
}

pub(super) type Server = Arc<Mutex<Script>>;

pub(super) fn page(rows: Vec<Document>) -> Document {
    doc! {"ok": 1, "cursor": {"id": 0_i64, "ns": format!("{DATABASE}.rows"), "firstBatch": rows}}
}

/// The answer to a command whose transaction the server has aborted.
pub(super) fn aborted() -> Document {
    doc! {"ok": 0, "code": 112_i32, "codeName": "WriteConflict", "errmsg": "aborted",
    "errorLabels": ["TransientTransactionError"]}
}

/// The answer to a command that the server refuses.
pub(super) fn refused() -> Document {
    doc! {"ok": 0, "code": 13_i32, "codeName": "Unauthorized", "errmsg": "refused"}
}

/// The answer to a commit whose result nobody knows.
pub(super) fn uncertain() -> Document {
    let mut reply = refused();
    reply.insert("errorLabels", vec!["UnknownTransactionCommitResult"]);
    reply
}

impl Script {
    /// Prepare the next answer to a read or an aggregate of this collection.
    pub(super) fn find(&mut self, collection: &'static str, answer: Document) {
        self.finds.entry(collection).or_default().push_back(answer);
    }

    fn reply(&mut self, name: &str, command: &Document) -> Document {
        let collection = command.get_str(name).unwrap_or_default();
        let done = || doc! {"ok": 1};
        let mut reply = match name {
            "find" | "aggregate" if !collection.is_empty() => self
                .finds
                .get_mut(collection)
                .and_then(VecDeque::pop_front)
                .unwrap_or_else(|| page(vec![])),
            "aggregate" => self.starts.pop_front().unwrap_or_else(done),
            "update" => self.updates.pop_front().unwrap_or_else(|| {
                let matched = i32::from(self.unmatched != Some(collection));
                doc! {"ok": 1, "n": matched, "nModified": matched}
            }),
            "insert" => self
                .inserts
                .pop_front()
                .unwrap_or_else(|| doc! {"ok": 1, "n": 1_i32}),
            "delete" => self
                .deletes
                .pop_front()
                .unwrap_or_else(|| doc! {"ok": 1, "n": 1_i32}),
            "commitTransaction" => self.commits.pop_front().unwrap_or_else(done),
            _ => done(),
        };
        if let Some(time) = self.time {
            reply.insert("operationTime", time);
        }
        reply
    }
}

/// Start the server and connect one client to it, bound to its database as the application binds it.
pub(super) async fn start() -> (Client, Server) {
    let (options, server) = options().await;
    (Client::with_options(options).unwrap(), server)
}

/// Lend the same scripted server to a pool that builds its own client epochs.
pub(super) async fn options() -> (ClientOptions, Server) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = Server::default();
    let played = Arc::clone(&server);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, Arc::clone(&played)));
        }
    });
    let options = ClientOptions::parse(format!("mongodb://{address}/")).await;
    let mut options = options.unwrap();
    cma_kit_mongo::session::bind(&mut options, DATABASE);
    (options, server)
}

/// One command from the parts of its message: its document, then the rows that the driver sends beside it.
fn command(mut parts: &[u8]) -> Document {
    assert_eq!(parts[0], 0, "the command document comes first");
    parts = &parts[1..];
    let mut command = Document::from_reader(&mut parts).unwrap();
    while let Some((kind, rest)) = parts.split_first() {
        assert_eq!(*kind, 1, "only rows follow the command document");
        let length = i32::from_le_bytes(rest[..4].try_into().unwrap()) as usize;
        let (part, others) = rest.split_at(length);
        let name = part[4..].split(|byte| *byte == 0).next().unwrap();
        let mut rows = &part[4 + name.len() + 1..];
        let mut sent = Vec::new();
        while !rows.is_empty() {
            sent.push(Document::from_reader(&mut rows).unwrap());
        }
        command.insert(std::str::from_utf8(name).unwrap(), sent);
        parts = others;
    }
    command
}

async fn serve(mut socket: TcpStream, server: Server) {
    let mut header = [0_u8; 16];
    while socket.read_exact(&mut header).await.is_ok() {
        let length = i32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let mut body = vec![0; length - header.len()];
        socket.read_exact(&mut body).await.unwrap();
        let command = command(&body[4..]);
        let name = command.keys().next().unwrap().clone();
        let reply = match name.as_str() {
            "hello" | "ismaster" | "isMaster" => doc! {
                "ok": 1, "isWritablePrimary": true, "ismaster": true, "msg": "isdbgrid",
                "logicalSessionTimeoutMinutes": 30_i32, "minWireVersion": 0, "maxWireVersion": 25,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000,
            },
            name => {
                let reply = {
                    let mut server = server.lock().unwrap();
                    let reply = match name {
                        "killSessions" if !server.kills.is_empty() => {
                            server.kills.pop_front().unwrap()
                        }
                        _ => Some(server.reply(name, &command)),
                    };
                    server.commands.push(command);
                    reply
                };
                let Some(reply) = reply else {
                    std::future::pending::<()>().await;
                    return;
                };
                reply
            }
        };
        let bson = mongodb::bson::serialize_to_vec(&reply).unwrap();
        let mut message = Vec::new();
        message.extend_from_slice(&(21 + bson.len() as i32).to_le_bytes());
        message.extend_from_slice(&1_i32.to_le_bytes());
        message.extend_from_slice(&header[4..8]);
        message.extend_from_slice(&2013_i32.to_le_bytes());
        message.extend_from_slice(&[0; 5]);
        message.extend_from_slice(&bson);
        if socket.write_all(&message).await.is_err() {
            return;
        }
    }
}

/// Take the commands since the last call.
pub(super) fn take(server: &Server) -> Vec<Document> {
    let mut commands = std::mem::take(&mut server.lock().unwrap().commands);
    // The driver closes its sessions whenever it likes.
    commands.retain(|command| !command.contains_key("endSessions"));
    commands
}

/// Take the commands since the last call, as name and collection.
pub(super) fn sent(server: &Server) -> Vec<String> {
    let named = |command: &Document| {
        let (name, value) = command.iter().next().unwrap();
        match value.as_str() {
            Some(collection) => format!("{name} {collection}"),
            None => name.clone(),
        }
    };
    take(server).iter().map(named).collect()
}
