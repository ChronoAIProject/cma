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

/// What one complete scan of a log asked for: the Agent, and whether its reads name a snapshot.
pub type Scan = (String, bool);

/// The answer to the complete scans of a log, and the scans that have asked for it.
#[derive(Default)]
struct Script {
    agent: Vec<Document>,
    log: Option<Document>,
    scans: Vec<Scan>,
}

impl Script {
    /// Answer the read of a whole log. The scan has read its Agent before, and both reads
    /// leave the commands of the test.
    fn answer(&mut self, command: &Document, commands: &mut Vec<Document>) -> Option<Document> {
        let whole =
            command.contains_key("sort") && command.get_str("find").ok() == Some("agent_log");
        if !whole {
            return None;
        }
        let filter = command.get_document("filter").unwrap();
        let agent = filter
            .get_str("agent_id")
            .ok()
            .filter(|_| filter.len() == 1)?;
        let log = self.log.clone()?;
        let on_agents = |read: &Document| read.get_str("find").ok() == Some("agents");
        let at = commands.iter().rposition(on_agents);
        let read = commands.remove(at.expect("the scan reads its Agent first"));
        let snapshot = |read: &Document| read.contains_key("readConcern");
        // Only the first command of a transaction names its snapshot.
        let transaction = |read: &Document| {
            let number = read.get("txnNumber").cloned();
            number.map(|number| (read.get("lsid").cloned(), number))
        };
        let same = transaction(command).is_some() && transaction(&read) == transaction(command);
        assert!(
            same || snapshot(&read) == snapshot(command),
            "one snapshot for both reads"
        );
        self.scans.push((agent.to_owned(), snapshot(command)));
        Some(log)
    }
}

#[derive(Clone)]
pub struct Peer {
    pub client: Client,
    commands: Arc<Mutex<Vec<Document>>>,
    script: Arc<Mutex<Script>>,
}

impl Peer {
    /// Start a peer. A command without an answer of the test succeeds and matches one row.
    pub async fn start(
        answer: impl Fn(&Document) -> Option<Document> + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let commands = Arc::<Mutex<Vec<Document>>>::default();
        let script = Arc::<Mutex<Script>>::default();
        let observed = (Arc::clone(&commands), Arc::clone(&script));
        let answer: Arc<Answer> = Arc::new(answer);
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, observed.clone(), Arc::clone(&answer)));
            }
        });
        let mut options = ClientOptions::parse(format!("mongodb://{address}/"))
            .await
            .unwrap();
        options.server_selection_timeout = Some(Duration::from_secs(5));
        let client = Client::with_options(options).unwrap();
        Self {
            client,
            commands,
            script,
        }
    }

    pub fn store(&self) -> CoreStore {
        CoreStore::new(self.client.database(DATABASE))
    }

    /// Answer every complete scan of a log with these rows. An Agent that the test does not store
    /// is absent for the scan.
    pub fn log(&self, rows: Vec<Document>) {
        let command = doc! {"find": "agent_log"};
        self.script.lock().unwrap().log = found(&command, rows);
    }

    /// Hold this Agent for the scans of a test that stores none itself.
    pub fn agent(&self, row: Document) {
        self.script.lock().unwrap().agent = vec![row];
    }

    /// Refuse every complete scan of a log with this text.
    pub fn refuse_log(&self, text: &str) {
        let refused = doc! {"ok": 0, "code": 8000, "errmsg": text};
        self.script.lock().unwrap().log = Some(refused);
    }

    /// Take the complete scans since the last call.
    pub fn scans(&self) -> Vec<Scan> {
        std::mem::take(&mut self.script.lock().unwrap().scans)
    }

    /// Take the commands since the last call, in the order of their arrival.
    pub fn sent(&self) -> Vec<Document> {
        std::mem::take(&mut self.commands.lock().unwrap())
    }
}

/// The answer to a find or an aggregate: one complete batch. A client that closes sends neither.
pub fn found(command: &Document, rows: Vec<Document>) -> Option<Document> {
    let named = command.get_str("find").or(command.get_str("aggregate"));
    let collection = named.ok()?;
    Some(doc! {"ok": 1, "cursor": {
        "id": 0_i64, "ns": format!("{DATABASE}.{collection}"), "firstBatch": rows,
    }})
}

type Observed = (Arc<Mutex<Vec<Document>>>, Arc<Mutex<Script>>);

async fn serve(mut socket: TcpStream, (observed, script): Observed, answer: Arc<Answer>) {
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
            reply(command, &observed, &script, &*answer)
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

/// Answer one command by the script of the scans, by the test, or as a write that matches one row.
fn reply(
    command: Document,
    observed: &Mutex<Vec<Document>>,
    script: &Mutex<Script>,
    answer: &Answer,
) -> Document {
    let (mut observed, mut script) = (observed.lock().unwrap(), script.lock().unwrap());
    if let Some(log) = script.answer(&command, &mut observed) {
        return log;
    }
    let scanned = script.log.is_some() && command.get_str("find").ok() == Some("agents");
    let agent = || scanned.then(|| found(&command, script.agent.clone()))?;
    let reply = answer(&command).or_else(agent);
    observed.push(command);
    reply.unwrap_or_else(|| doc! {"ok": 1, "n": 1_i32, "nModified": 1_i32})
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
