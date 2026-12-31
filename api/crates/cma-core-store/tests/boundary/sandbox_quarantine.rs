use std::cell::RefCell;
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};

use cma_core_store::sandbox_quarantine::{
    contains, exclude, retained,
    rules::{
        first_look, marks_one_row, quarantine_step, recheck, Checked, CurrentRow, FirstLook, Kept,
        QuarantineEnd, QuarantineStage, QuarantineStep,
    },
    QuarantineParts, FIELD,
};
use cma_kit_mongo::transactions::CommitResolution;
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    Client, Collection,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const CLAIM: &str = "claim";
const ID: &str = "sbx_a";

thread_local! {
    static REPORTS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn report(text: String) {
    REPORTS.with_borrow_mut(|reports| reports.push(text));
}

fn reports() -> Vec<String> {
    REPORTS.with_borrow_mut(std::mem::take)
}

fn read_sandbox(row: &Document) -> Result<Sandbox, SandboxStoreError> {
    match row.get_str("record") {
        Ok("healthy") => Ok(crate::legacy_receipts::sandbox(ID)),
        _ => Err(SandboxStoreError::Corrupt("fixture".into())),
    }
}

fn without_claim(mut filter: Document) -> Document {
    filter.insert(CLAIM, doc! {"$exists": false});
    filter
}

const PARTS: QuarantineParts = QuarantineParts {
    read_sandbox,
    claim_field: CLAIM,
    without_claim,
    log_held_document: |collection, id| report(format!("held {collection} {id:?}")),
    report_failure: |_, can_be_stored| report(format!("failure {can_be_stored}")),
    report_contention: || report("contention".into()),
};

/// What the scripted server answers to the read, the write and the commit.
#[derive(Clone)]
struct Script {
    found: Option<Document>,
    write: Document,
    find_error: Option<Document>,
}

type Commands = Arc<Mutex<Vec<Document>>>;

async fn server(script: Script) -> (Collection<Document>, Commands) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let commands = Commands::default();
    let observed = Arc::clone(&commands);
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            tokio::spawn(serve(socket, script.clone(), Arc::clone(&observed)));
        }
    });
    let client = Client::with_uri_str(format!("mongodb://{address}/"))
        .await
        .unwrap();
    (
        client.database("quarantine").collection("sandboxes"),
        commands,
    )
}

async fn serve(mut socket: TcpStream, script: Script, observed: Commands) {
    let mut header = [0_u8; 16];
    while socket.read_exact(&mut header).await.is_ok() {
        let length = i32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let mut body = vec![0; length - header.len()];
        socket.read_exact(&mut body).await.unwrap();
        let command = Document::from_reader(&body[5..]).unwrap();
        let name = command.keys().next().unwrap().to_lowercase();
        let reply = match name.as_str() {
            "hello" | "ismaster" => doc! {
                "ok": 1, "isWritablePrimary": true, "ismaster": true, "msg": "isdbgrid",
                "logicalSessionTimeoutMinutes": 30_i32, "minWireVersion": 0, "maxWireVersion": 25,
                "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
                "maxWriteBatchSize": 100_000,
            },
            "find" => script.find_error.clone().unwrap_or_else(|| {
                let rows = script.found.iter().cloned().map(Bson::Document);
                doc! {"ok": 1, "cursor": {
                    "id": 0_i64, "ns": "quarantine.sandboxes", "firstBatch": rows.collect::<Vec<_>>(),
                }}
            }),
            "aggregate" => doc! {"ok": 1, "cursor": {
                "id": 0_i64, "ns": "quarantine.sandboxes", "firstBatch": [],
            }},
            "update" => script.write.clone(),
            _ => doc! {"ok": 1},
        };
        if name != "hello" && name != "ismaster" {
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

/// The commands that matter here, without the barrier read and the end of a session.
fn names(commands: &Commands) -> Vec<String> {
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

fn damaged() -> Document {
    doc! {"_id": ID, "document_schema_version": 1_i64, "record": "malformed"}
}

fn matched(count: i32) -> Script {
    Script {
        found: Some(damaged()),
        write: doc! {"ok": 1, "n": count, "nModified": count},
        find_error: None,
    }
}

fn failure(code: i32, transient: bool) -> Document {
    let labels: &[&str] = if transient {
        &["TransientTransactionError"]
    } else {
        &[]
    };
    doc! {"ok": 0, "code": code, "codeName": "Fixture", "errmsg": "fixture", "errorLabels": labels}
}

#[test]
fn a_marked_row_is_never_selected() {
    for mark in [
        Bson::Null,
        Bson::Boolean(false),
        doc! {"reason": "x"}.into(),
    ] {
        assert!(contains(&doc! {"_id": ID, FIELD: mark}));
    }
    assert!(!contains(&damaged()));
    assert!(!contains(&doc! {"record": {FIELD: true}}));
    assert_eq!(
        exclude(doc! {"status": "paused"}),
        doc! {"status": "paused", "retained_sandbox_quarantine": {"$exists": false}}
    );
}

#[test]
fn a_first_look_passes_over_marks_and_serves_healthy_rows() {
    assert_eq!(first_look(true, Some(7)), FirstLook::Held);
    assert_eq!(first_look(true, None::<u8>), FirstLook::Held);
    assert_eq!(first_look(false, Some(7)), FirstLook::Healthy(7));
    assert_eq!(first_look(false, None::<u8>), FirstLook::Damaged);
}

#[test]
fn a_recheck_marks_only_a_row_that_is_still_damaged() {
    assert_eq!(recheck(None::<CurrentRow<u8>>), Checked::Kept(Kept::Gone));
    for bits in 0..8 {
        let [known, readable, claimed] = [1, 2, 4].map(|bit| bits & bit != 0);
        let checked = recheck(Some(CurrentRow {
            known,
            healthy: readable.then_some(7),
            claimed,
        }));
        let expected = match (known, readable, claimed) {
            (false, _, _) => Checked::Kept(Kept::Unknown),
            (true, true, _) => Checked::Kept(Kept::Healthy(7)),
            (true, false, true) => Checked::Kept(Kept::Claimed),
            (true, false, false) => Checked::Damaged,
        };
        assert_eq!(checked, expected);
    }
    assert_eq!(
        [0, 1, 2, u64::MAX].map(marks_one_row),
        [false, true, false, false]
    );
}

#[test]
fn only_a_lost_attempt_is_repeated() {
    let step = quarantine_step::<u8, &str>;
    let refused = |text, can_be_stored| QuarantineStep::Refused {
        text,
        can_be_stored,
        error: "driver",
    };
    let sent = |resolution| step(QuarantineEnd::Sent(resolution));
    assert_eq!(sent(CommitResolution::Committed), QuarantineStep::Marked);
    assert_eq!(
        sent(CommitResolution::Retry("driver")),
        QuarantineStep::Again
    );
    assert_eq!(
        sent(CommitResolution::Unknown("driver")),
        QuarantineStep::Again
    );
    assert_eq!(
        sent(CommitResolution::Failed("driver")),
        refused("cannot commit retained Sandbox quarantine", true)
    );
    assert_eq!(step(QuarantineEnd::Unmatched), QuarantineStep::Again);
    assert_eq!(
        step(QuarantineEnd::Kept(Kept::Healthy(7))),
        QuarantineStep::Kept(Kept::Healthy(7))
    );
    for (stage, text, repeats, can_be_stored) in [
        (
            QuarantineStage::Session,
            "cannot start retained Sandbox quarantine session",
            false,
            false,
        ),
        (
            QuarantineStage::Begin,
            "cannot start retained Sandbox quarantine transaction",
            true,
            false,
        ),
        (
            QuarantineStage::Recheck,
            "cannot recheck retained Sandbox before quarantine",
            true,
            false,
        ),
        (
            QuarantineStage::Write,
            "cannot quarantine retained Sandbox",
            true,
            true,
        ),
    ] {
        let failed = |transient| {
            step(QuarantineEnd::Failed {
                stage,
                transient,
                error: "driver",
            })
        };
        assert_eq!(failed(false), refused(text, can_be_stored));
        let expected = if repeats {
            QuarantineStep::Again
        } else {
            refused(text, can_be_stored)
        };
        assert_eq!(failed(true), expected, "{stage:?}");
    }
}

#[tokio::test]
async fn a_row_that_needs_no_recheck_sends_no_command() {
    let (rows, commands) = server(matched(1)).await;
    let mut marked = damaged();
    marked.insert(FIELD, "legacy-marker");
    assert_eq!(retained(&rows, marked, PARTS).await, Ok(None));
    let healthy = doc! {"_id": ID, "record": "healthy"};
    let read = read_sandbox(&healthy).unwrap();
    assert_eq!(retained(&rows, healthy, PARTS).await, Ok(Some(read)));
    let refused = retained(&rows, doc! {"record": "malformed"}, PARTS).await;
    assert_eq!(
        refused,
        Err("retained Sandbox is missing its Mongo identity".into())
    );
    assert!(commands.lock().unwrap().is_empty() && reports().is_empty());
}

#[tokio::test]
async fn a_damaged_row_is_marked_once_under_its_exact_identity() {
    let (rows, commands) = server(matched(1)).await;
    assert_eq!(retained(&rows, damaged(), PARTS).await, Ok(None));
    assert_eq!(names(&commands), ["find", "update", "commitTransaction"]);
    assert!(reports().is_empty());
    let commands = commands.lock().unwrap();
    let sent = |name| {
        commands
            .iter()
            .find(|command| command.contains_key(name))
            .unwrap()
    };
    let unmarked = doc! {"_id": {"$eq": ID}, FIELD: {"$exists": false}};
    assert_eq!(sent("find").get_document("filter").unwrap(), &unmarked);
    let update = sent("update").get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    assert_eq!(update.get_document("q").unwrap(), &without_claim(unmarked));
    let set = update.get_document("u").unwrap();
    let marker = set
        .get_document("$set")
        .unwrap()
        .get_document(FIELD)
        .unwrap();
    assert_eq!((set.len(), set.get_document("$set").unwrap().len()), (1, 1));
    assert_eq!(marker.keys().collect::<Vec<_>>(), ["reason", "detected_at"]);
    assert_eq!(
        marker.get_str("reason").unwrap(),
        "invalid_retained_sandbox"
    );
}

#[tokio::test]
async fn a_kept_row_ends_its_transaction_without_a_write() {
    let row = |version: i64, record: &str, claimed: bool| {
        let mut row = doc! {"_id": ID, "document_schema_version": version, "record": record};
        if claimed {
            row.insert(CLAIM, doc! {"deletion_id": "adl_a"});
        }
        Some(row)
    };
    let healthy = || Some(crate::legacy_receipts::sandbox(ID));
    let held = vec![format!("held sandboxes {:?}", Some(&Bson::from(ID)))];
    for (found, kept, reported) in [
        (None, None, vec![]),
        (row(1, "healthy", false), healthy(), vec![]),
        (row(1, "healthy", true), healthy(), vec![]),
        (row(1, "malformed", true), None, vec![]),
        // The envelope is judged before the record and the claim.
        (row(99, "malformed", false), None, held.clone()),
        (row(99, "healthy", true), None, held),
    ] {
        let label = format!("{found:?}");
        let script = Script {
            found,
            ..matched(1)
        };
        let (rows, commands) = server(script).await;
        assert_eq!(retained(&rows, damaged(), PARTS).await, Ok(kept), "{label}");
        assert_eq!(names(&commands), ["find", "abortTransaction"], "{label}");
        assert_eq!(reports(), reported, "{label}");
    }
}

#[tokio::test]
async fn a_row_that_keeps_changing_ends_after_five_attempts() {
    let (rows, commands) = server(matched(0)).await;
    let ended = retained(&rows, damaged(), PARTS).await;
    assert_eq!(
        ended,
        Err("retained Sandbox changed during quarantine".into())
    );
    assert_eq!(
        names(&commands),
        ["find", "update", "abortTransaction"].repeat(5)
    );
    assert_eq!(reports(), ["contention"]);
}

#[tokio::test]
async fn a_failure_keeps_its_stage_and_the_label_of_the_driver() {
    let write = |error| Script {
        write: error,
        ..matched(1)
    };
    let find = |error| Script {
        find_error: Some(error),
        ..matched(1)
    };
    for (script, sent, attempts, text, reported) in [
        (
            find(failure(8, false)),
            vec!["find", "abortTransaction"],
            1,
            "cannot recheck retained Sandbox before quarantine",
            "failure false",
        ),
        (
            find(failure(112, true)),
            vec!["find", "abortTransaction"],
            5,
            "retained Sandbox changed during quarantine",
            "contention",
        ),
        (
            write(failure(8, false)),
            vec!["find", "update", "abortTransaction"],
            1,
            "cannot quarantine retained Sandbox",
            "failure true",
        ),
        (
            write(failure(112, true)),
            vec!["find", "update", "abortTransaction"],
            5,
            "retained Sandbox changed during quarantine",
            "contention",
        ),
    ] {
        let (rows, commands) = server(script).await;
        let ended = retained(&rows, damaged(), PARTS).await;
        assert_eq!(ended, Err(text.into()));
        assert_eq!(names(&commands), sent.repeat(attempts), "{text}");
        assert_eq!(reports(), [reported], "{text}");
    }
}

/// No server listens here. The transaction starts with a read, so it cannot begin.
#[tokio::test]
async fn a_transaction_that_cannot_begin_is_refused_with_its_error() {
    let uri = "mongodb://127.0.0.1:1/?serverSelectionTimeoutMS=50&connectTimeoutMS=50";
    let client = Client::with_uri_str(uri).await.unwrap();
    let rows = client.database("quarantine").collection("sandboxes");
    thread_local!(static SEEN: RefCell<Option<Error>> = const { RefCell::new(None) });
    let parts = QuarantineParts {
        report_failure: |error, can_be_stored| {
            assert!(!can_be_stored);
            SEEN.set(Some(error.clone()));
        },
        ..PARTS
    };
    let ended = retained(&rows, damaged(), parts).await;
    assert_eq!(
        ended,
        Err("cannot start retained Sandbox quarantine transaction".into())
    );
    let error = SEEN.take().unwrap();
    assert!(cma_kit_mongo::transactions::server_selection_failed(&error));
}
