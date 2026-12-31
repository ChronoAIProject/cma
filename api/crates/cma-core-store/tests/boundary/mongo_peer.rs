//! A MongoDB peer for one test. It records every command and sends the answers of the test.
use cma_core_store::CoreStore;
use mongodb::bson::{doc, DateTime, Document};
use mongodb::{options::ClientOptions, Client};
use std::io::Cursor;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const DATABASE: &str = "peer_fixture";

/// The time that the peer names when it is asked for its clock.
pub const SERVER_TIME_MS: i64 = 1_800_000_000_000;

type Answer = dyn Fn(&Document) -> Option<Document> + Send + Sync;

pub struct Peer {
    pub client: Client,
    commands: Arc<Mutex<Vec<Document>>>,
}

impl Peer {
    /// Start a peer. A command without an answer of the test succeeds and matches one row.
    pub async fn start(
        answer: impl Fn(&Document) -> Option<Document> + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let commands = Arc::<Mutex<Vec<Document>>>::default();
        let observed = Arc::clone(&commands);
        let answer: Arc<Answer> = Arc::new(answer);
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, Arc::clone(&observed), Arc::clone(&answer)));
            }
        });
        let mut options = ClientOptions::parse(format!("mongodb://{address}/"))
            .await
            .unwrap();
        options.server_selection_timeout = Some(Duration::from_secs(5));
        let client = Client::with_options(options).unwrap();
        Self { client, commands }
    }

    pub fn store(&self) -> CoreStore {
        CoreStore::new(self.client.database(DATABASE))
    }

    /// Take the commands since the last call, in the order of their arrival.
    pub fn sent(&self) -> Vec<Document> {
        std::mem::take(&mut self.commands.lock().unwrap())
    }
}

/// The answer to a find or an aggregate: one complete batch.
pub fn found(command: &Document, rows: Vec<Document>) -> Option<Document> {
    let named = command.get_str("find").or(command.get_str("aggregate"));
    let collection = named.unwrap();
    Some(doc! {"ok": 1, "cursor": {
        "id": 0_i64, "ns": format!("{DATABASE}.{collection}"), "firstBatch": rows,
    }})
}

async fn serve(mut socket: TcpStream, observed: Arc<Mutex<Vec<Document>>>, answer: Arc<Answer>) {
    let mut header = [0_u8; 16];
    while socket.read_exact(&mut header).await.is_ok() {
        let length = i32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let mut body = vec![0; length - header.len()];
        socket.read_exact(&mut body).await.unwrap();
        let command = command(&body);
        let name = command.keys().next().unwrap().clone();
        let reply = if name == "hello" || name.eq_ignore_ascii_case("ismaster") {
            doc! {
                "ok": 1, "isWritablePrimary": true, "ismaster": true, "msg": "isdbgrid",
                "logicalSessionTimeoutMinutes": 30_i32, "minWireVersion": 0, "maxWireVersion": 25,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000,
                "localTime": DateTime::from_millis(SERVER_TIME_MS),
            }
        } else {
            let reply = answer(&command);
            observed.lock().unwrap().push(command);
            reply.unwrap_or_else(|| doc! {"ok": 1, "n": 1_i32, "nModified": 1_i32})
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

/// Read the command, and put the rows of a separate section back under their field name.
fn command(body: &[u8]) -> Document {
    assert_eq!(body[4], 0, "the command document comes first");
    let mut rest = Cursor::new(&body[5..]);
    let mut command = Document::from_reader(&mut rest).unwrap();
    let mut rest = &body[5 + rest.position() as usize..];
    while rest.first() == Some(&1) {
        let end = 1 + i32::from_le_bytes(rest[1..5].try_into().unwrap()) as usize;
        let name = 5 + rest[5..].iter().position(|byte| *byte == 0).unwrap();
        let field = std::str::from_utf8(&rest[5..name]).unwrap();
        let mut rows = Cursor::new(&rest[name + 1..end]);
        let mut values = Vec::new();
        while (rows.position() as usize) < end - name - 1 {
            values.push(Document::from_reader(&mut rows).unwrap());
        }
        command.insert(field, values);
        rest = &rest[end..];
    }
    command
}
