use cma_core_store::agent_log_segments::transaction_scope::{
    rules::{same_transaction, TransactionStamp},
    TransactionScope,
};
use cma_core_store::transaction_terminal::publication::{publication_scope, PublicationFence};
use cma_kit_mongo::transactions::server_selection_failed;
use futures_util::future::BoxFuture;
use mongodb::bson::{doc, Bson, Document};
use mongodb::{error::Error, options::ClientOptions, Client, ClientSession, Collection};
use std::net::Ipv4Addr;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const DATABASE: &str = "scope_fixture";

pub(super) type Commands = Arc<Mutex<Vec<Document>>>;

#[derive(Default)]
struct Fence(AtomicUsize);

impl PublicationFence for Fence {
    fn fence<'a>(&'a self, _session: &'a mut ClientSession) -> BoxFuture<'a, Result<(), Error>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }
}

/// One start form, with the commands and the fences it needs outside and inside a publication scope.
#[derive(Clone, Copy, Debug)]
enum Start {
    Ordinary,
    AgentControl,
    CreatePublication,
    Retirement,
    OfflineRemoval,
}

const STARTS: [(Start, [usize; 2], usize); 5] = [
    (Start::Ordinary, [1, 1], 1),
    (Start::AgentControl, [1, 1], 1),
    (Start::CreatePublication, [1, 1], 1),
    (Start::Retirement, [0, 1], 1),
    (Start::OfflineRemoval, [1, 1], 0),
];

impl Start {
    async fn open(self, session: &mut ClientSession) -> Result<TransactionScope<'_>, Error> {
        match self {
            Start::Ordinary => TransactionScope::start(session).await,
            Start::Retirement => TransactionScope::start_retirement(session).await,
            Start::OfflineRemoval => {
                TransactionScope::start_workspace_offline_removal(session).await
            }
            Start::AgentControl => TransactionScope::start_agent_control(session)
                .await
                .map_err(|failure| failure.error),
            Start::CreatePublication => TransactionScope::start_create_publication(session)
                .await
                .map_err(|failure| failure.error),
        }
    }
}

async fn client(address: &str) -> Client {
    let mut options = ClientOptions::parse(format!("mongodb://{address}/"))
        .await
        .unwrap();
    options.default_database = Some(DATABASE.into());
    options.server_selection_timeout = Some(Duration::from_millis(if address == "127.0.0.1:1" {
        20
    } else {
        5_000
    }));
    Client::with_options(options).unwrap()
}

/// A server that accepts every command and records it in the order of arrival.
pub(super) async fn server() -> (Client, Commands) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let commands = Commands::default();
    let observed = Arc::clone(&commands);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, Arc::clone(&observed)));
        }
    });
    (client(&address).await, commands)
}

async fn serve(mut socket: TcpStream, observed: Commands) {
    let mut header = [0_u8; 16];
    while socket.read_exact(&mut header).await.is_ok() {
        let length = i32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let mut body = vec![0; length - header.len()];
        socket.read_exact(&mut body).await.unwrap();
        assert_eq!(body[4], 0, "the command document comes first");
        let command = Document::from_reader(&body[5..]).unwrap();
        let name = command.keys().next().unwrap().clone();
        let reply = match name.as_str() {
            "hello" | "ismaster" | "isMaster" => doc! {
                "ok": 1, "isWritablePrimary": true, "ismaster": true, "msg": "isdbgrid",
                "logicalSessionTimeoutMinutes": 30_i32, "minWireVersion": 0, "maxWireVersion": 25,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000,
            },
            "find" => doc! {"ok": 1, "cursor": {
                "id": 0_i64, "ns": format!("{DATABASE}.rows"), "firstBatch": [{"_id": "row"}],
            }},
            _ => doc! {"ok": 1, "n": 1_i32, "nModified": 1_i32},
        };
        if !name.eq_ignore_ascii_case("ismaster") && name != "hello" {
            observed.lock().unwrap().push(command);
        }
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

fn take(commands: &Commands) -> Vec<Document> {
    std::mem::take(&mut commands.lock().unwrap())
}

fn rows(client: &Client, name: &str) -> Collection<Document> {
    client.database(DATABASE).collection(name)
}

#[test]
fn a_proof_counts_only_in_its_own_transaction() {
    let (session, other) = (doc! {"id": "a"}, doc! {"id": "b"});
    let duplicate = session.clone();
    let stamp = |session, nonce| TransactionStamp { session, nonce };
    let accepted = |proof| same_transaction(stamp(&session, 7), proof, Document::eq);
    assert!(accepted(stamp(&duplicate, 7)));
    assert!(!accepted(stamp(&session, 8)));
    assert!(!accepted(stamp(&other, 7)));
    assert!(!accepted(stamp(&other, 8)));
}

#[tokio::test]
async fn no_scope_exists_without_a_started_transaction() {
    for (start, _, _) in STARTS {
        // A client that has failed once refuses its next transaction without looking for a server.
        let unreachable = client("127.0.0.1:1").await;
        let fence = Arc::new(Fence::default());
        let mut session = unreachable.start_session().await.unwrap();
        let refused = publication_scope(Arc::clone(&fence) as _, start.open(&mut session))
            .await
            .err()
            .unwrap();
        assert!(server_selection_failed(&refused), "{start:?}: {refused:?}");
        assert_eq!(fence.0.load(Ordering::SeqCst), 0, "{start:?}");
    }
}

#[tokio::test]
async fn every_start_reads_before_its_fence_and_only_a_settlement_goes_without() {
    let (client, commands) = server().await;
    for (start, [outside, inside], fences) in STARTS {
        let mut session = client.start_session().await.unwrap();
        let scope = start.open(&mut session).await.unwrap();
        let sent = take(&commands);
        assert_eq!(sent.len(), outside, "{start:?} outside a publication scope");
        assert!(sent.iter().all(opens_a_snapshot), "{start:?}: {sent:?}");
        scope.release().abort_transaction().await.unwrap();

        take(&commands);
        let fence = Arc::new(Fence::default());
        let mut session = client.start_session().await.unwrap();
        let scope = publication_scope(Arc::clone(&fence) as _, start.open(&mut session))
            .await
            .unwrap();
        let sent = take(&commands);
        assert_eq!(sent.len(), inside, "{start:?} inside a publication scope");
        assert!(sent.iter().all(opens_a_snapshot), "{start:?}: {sent:?}");
        assert_eq!(fence.0.load(Ordering::SeqCst), fences, "{start:?}");
        scope.release().abort_transaction().await.unwrap();
        take(&commands);
    }
}

/// The barrier is the first command of its transaction and reads no collection.
fn opens_a_snapshot(command: &Document) -> bool {
    let concern = command.get_document("readConcern").unwrap();
    command.get_i32("aggregate").ok() == Some(1)
        && command.get_bool("startTransaction").ok() == Some(true)
        && command.get_bool("autocommit").ok() == Some(false)
        && concern.get_str("level").ok() == Some("snapshot")
}

#[tokio::test]
async fn a_scope_reads_and_writes_only_in_its_own_transaction() {
    let (client, commands) = server().await;
    let mut session = client.start_session().await.unwrap();
    let mut scope = TransactionScope::start(&mut session).await.unwrap();
    let proof = scope.identity();
    assert_eq!(scope.require(&proof), Ok(()));
    let opened = take(&commands).remove(0);

    let filter = || doc! {"_id": "row", "document_schema_version": 1_i64};
    let (sandboxes, agents) = (rows(&client, "sandboxes"), rows(&client, "agents"));
    let row = Some(doc! {"_id": "row"});
    assert_eq!(scope.find_one(&sandboxes, filter()).await.unwrap(), row);
    assert_eq!(scope.find_one(&agents, filter()).await.unwrap(), row);
    let fields = scope.find_projected(&agents, filter(), doc! {"_id": 1_i32});
    assert_eq!(fields.await.unwrap(), row);
    let page = scope.find_page(&agents, filter(), doc! {"_id": 1_i32}, 2);
    assert_eq!(page.await.unwrap(), vec![doc! {"_id": "row"}]);
    let written = scope
        .update_one(&sandboxes, filter(), doc! {"$set": {"a": 1_i32}})
        .await
        .unwrap();
    assert_eq!(written.matched_count, 1);
    scope
        .insert_one(&agents, doc! {"_id": "new"})
        .await
        .unwrap();

    let sent = take(&commands);
    let names: Vec<_> = sent
        .iter()
        .map(|sent| sent.keys().next().unwrap())
        .collect();
    assert_eq!(names, ["find", "find", "find", "find", "update", "insert"]);
    for command in &sent {
        assert_eq!(command.get("txnNumber"), opened.get("txnNumber"));
        assert_eq!(command.get("lsid"), opened.get("lsid"));
        assert!(!command.contains_key("startTransaction"));
    }
    // Only a Sandbox or Workspace row has the ordinary-work envelope.
    let versions = |command: &Document| {
        let filter = command.get_document("filter").unwrap();
        filter.get("document_schema_version").unwrap().clone()
    };
    assert!(matches!(versions(&sent[0]), Bson::Document(_)));
    assert_eq!(versions(&sent[1]), Bson::Int64(1));
    let projection = sent[2].get_document("projection").unwrap();
    assert_eq!(projection, &doc! {"_id": 1_i32});
    assert_eq!(sent[3].get_i64("limit").unwrap(), 2);
    assert!(!sent[3].contains_key("projection"));

    // A refused page sends nothing.
    for limit in [0, 257] {
        let page = scope.find_page(&agents, doc! {}, doc! {}, limit).await;
        assert_eq!(
            page.unwrap_err().get_custom::<&str>(),
            Some(&"transaction page limit must be 1..=256")
        );
    }
    assert!(take(&commands).is_empty());

    // The same session starts a later transaction, which refuses the earlier proof.
    scope.release().abort_transaction().await.unwrap();
    let later = TransactionScope::start(&mut session).await.unwrap();
    assert!(later.require(&proof).is_err());
    assert_eq!(later.require(&later.identity()), Ok(()));
}
