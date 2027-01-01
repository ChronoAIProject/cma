//! A MongoDB server for tests. It answers every command as the test says and keeps the commands.

use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};

use mongodb::{
    bson::{doc, Bson, Document},
    Client,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A reply with this field is never sent.
pub const UNANSWERED: &str = "unanswered";

pub type Commands = Arc<Mutex<Vec<Document>>>;
type Answer = Arc<dyn Fn(&str, &Document) -> Document + Send + Sync>;

/// Start a server. The answer gets the name and the document of every command after the handshake.
pub async fn server(
    answer: impl Fn(&str, &Document) -> Document + Send + Sync + 'static,
) -> (Client, Commands) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let commands = Commands::default();
    let observed = Arc::clone(&commands);
    let answer: Answer = Arc::new(answer);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, Arc::clone(&answer), Arc::clone(&observed)));
        }
    });
    let client = Client::with_uri_str(format!("mongodb://{address}/"))
        .await
        .unwrap();
    (client, commands)
}

async fn serve(mut socket: TcpStream, answer: Answer, observed: Commands) {
    let mut header = [0_u8; 16];
    while socket.read_exact(&mut header).await.is_ok() {
        let length = i32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let mut body = vec![0; length - header.len()];
        socket.read_exact(&mut body).await.unwrap();
        let mut command = Document::from_reader(&body[5..]).unwrap();
        let end = 5 + i32::from_le_bytes(body[5..9].try_into().unwrap()) as usize;
        add_lists(&mut command, &body[end..]);
        let name = command.keys().next().unwrap().clone();
        let reply = if name == "hello" || name.eq_ignore_ascii_case("ismaster") {
            doc! {
                "ok": 1, "isWritablePrimary": true, "ismaster": true, "msg": "isdbgrid",
                "logicalSessionTimeoutMinutes": 30_i32, "minWireVersion": 0, "maxWireVersion": 25,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000,
            }
        } else {
            let reply = answer(&name, &command);
            observed.lock().unwrap().push(command);
            if reply.contains_key(UNANSWERED) {
                std::future::pending::<()>().await;
            }
            reply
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

/// A bulk write sends its writes in lists behind the command. Keep each list under its name.
fn add_lists(command: &mut Document, mut lists: &[u8]) {
    while let Some((1, list)) = lists.split_first() {
        let size = i32::from_le_bytes(list[..4].try_into().unwrap()) as usize;
        let (list, rest) = list.split_at(size);
        let name = list[4..].iter().position(|byte| *byte == 0).unwrap() + 4;
        let (mut rows, mut row) = (Vec::new(), &list[name + 1..]);
        while !row.is_empty() {
            rows.push(Bson::Document(Document::from_reader(&mut row).unwrap()));
        }
        command.insert(std::str::from_utf8(&list[4..name]).unwrap(), rows);
        lists = rest;
    }
}

/// The answer to a bulk write in which every update matched this many rows.
pub fn bulk_written(command: &Document, updated: i32) -> Document {
    let mut inserted = 0;
    let answers = command.get_array("ops").unwrap().iter().zip(0_i32..);
    let answers = answers.map(|(write, index)| {
        if write.as_document().unwrap().contains_key("insert") {
            inserted += 1;
            doc! {"ok": 1.0, "idx": index, "n": 1}
        } else {
            doc! {"ok": 1.0, "idx": index, "n": updated, "nModified": updated}
        }
    });
    let mut answer = found(answers);
    let cursor = answer.get_document_mut("cursor").unwrap();
    cursor.insert("ns", "admin.$cmd.bulkWrite");
    let updates = command.get_array("ops").unwrap().len() as i32 - inserted;
    answer.extend(doc! {
        "nErrors": 0, "nInserted": inserted, "nMatched": updates * updated,
        "nModified": updates * updated, "nUpserted": 0, "nDeleted": 0,
    });
    answer
}

pub fn accepted() -> Document {
    doc! {"ok": 1}
}

/// The answer to a read: these rows and no more.
pub fn found(rows: impl IntoIterator<Item = Document>) -> Document {
    let rows: Vec<_> = rows.into_iter().map(Bson::Document).collect();
    doc! {"ok": 1, "cursor": {"id": 0_i64, "ns": "fixture.rows", "firstBatch": rows}}
}

/// The answer to an update that matched this many rows.
pub fn matched(count: i32) -> Document {
    doc! {"ok": 1, "n": count, "nModified": count}
}

/// The commands that matter to a store, without the barrier read and the end of a session.
pub fn names(commands: &Commands) -> Vec<String> {
    let known = ["find", "update", "commitTransaction", "abortTransaction"];
    let observed = commands.lock().unwrap();
    let first = observed
        .iter()
        .map(|command| command.keys().next().unwrap());
    first
        .filter(|name| known.contains(&name.as_str()))
        .cloned()
        .collect()
}

/// The answer of a command that failed, with or without the driver's label for a repeat.
pub fn failure(code: i32, transient: bool) -> Document {
    let labels: &[&str] = if transient {
        &["TransientTransactionError"]
    } else {
        &[]
    };
    doc! {"ok": 0, "code": code, "codeName": "Fixture", "errmsg": "fixture", "errorLabels": labels}
}
