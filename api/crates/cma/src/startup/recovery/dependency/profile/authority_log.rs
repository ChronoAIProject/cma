use super::*;
use layer2_core::SHARD_BUCKET_COUNT;
use serde_json::{json, Value};
use std::collections::HashMap;

const CONTROL_APP: &str = "e1-authority-profile-control";
const HELD_MARKER: &str = "e1-provider-inventory-held";
const FLUSHED_MARKER: &str = "e1-provider-inventory-flushed";
const CLIENT_METADATA: i64 = 51800;
const COMMAND_RECEIVED: i64 = 21965;
const COMMAND_COMPLETED: i64 = 51803;
// Scoped recovery reads 32 candidates plus one row to detect a continuation.
const PAGE_LIMIT: i64 = 33;

pub(in crate::startup::recovery) async fn mark_inventory(
    db: &Database,
    flushed: bool,
) -> mongodb::error::Result<()> {
    let comment = if flushed { FLUSHED_MARKER } else { HELD_MARKER };
    db.run_command(doc! {"ping": 1, "comment": comment}).await?;
    Ok(())
}

#[derive(Clone, Copy)]
enum AuthorityClient {
    Serving,
    Control,
}

struct StartedPage {
    client: AuthorityClient,
    command: Value,
    after_flush: bool,
}

pub(in crate::startup::recovery) struct AuthorityLog {
    admin: Database,
    previous_verbosity: Document,
    database: String,
    namespace: String,
    next_record: usize,
    clients: HashMap<String, AuthorityClient>,
    pending: HashMap<String, StartedPage>,
    early_start: bool,
    held_marker: bool,
    flushed_marker: bool,
    control_completed: bool,
    released_page_completed: bool,
}

impl AuthorityLog {
    pub(in crate::startup::recovery) async fn enable(db: &Database) -> Self {
        let admin = db.client().database("admin");
        let previous_verbosity = admin
            .run_command(doc! {"getParameter": 1, "logComponentVerbosity": 1})
            .await
            .unwrap()
            .get_document("logComponentVerbosity")
            .unwrap()
            .clone();
        admin
            .run_command(doc! {
                "setParameter": 1, "logComponentVerbosity": {"command": {"verbosity": 2}},
            })
            .await
            .unwrap();
        let (next_record, _) = server_log(&admin).await;
        Self {
            admin,
            previous_verbosity,
            database: db.name().to_owned(),
            namespace: format!("{}.sandboxes", db.name()),
            next_record,
            clients: HashMap::new(),
            pending: HashMap::new(),
            early_start: false,
            held_marker: false,
            flushed_marker: false,
            control_completed: false,
            released_page_completed: false,
        }
    }

    pub(in crate::startup::recovery) async fn restore(self) {
        self.admin
            .run_command(doc! {
                "setParameter": 1, "logComponentVerbosity": self.previous_verbosity,
            })
            .await
            .unwrap();
    }

    pub(in crate::startup::recovery) async fn check_control(&mut self, db: &Database, uri: &str) {
        let mut options = mongodb::options::ClientOptions::parse(uri).await.unwrap();
        options.app_name = Some(CONTROL_APP.to_owned());
        let control = mongodb::Client::with_options(options)
            .unwrap()
            .database(db.name());
        let buckets = (0..SHARD_BUCKET_COUNT).map(i32::from).collect::<Vec<_>>();
        let mut cursor = control
            .collection::<Document>("sandboxes")
            .find(doc! {
                "shard_id": {"$in": buckets},
                "retained_sandbox_quarantine": {"$exists": false},
            })
            .sort(doc! {"_id": 1})
            .limit(PAGE_LIMIT)
            .await
            .unwrap();
        assert!(cursor.advance().await.unwrap());
        self.refresh().await;
        assert!(
            self.control_completed,
            "Mongo must log control receipt and completion"
        );
        assert!(
            !self.early_start,
            "reconciliation must wait for provider inventory"
        );
    }

    pub(in crate::startup::recovery) async fn saw_released_page(
        &mut self,
    ) -> Result<bool, &'static str> {
        self.refresh().await;
        if self.early_start {
            return Err("Mongo received a serving page before inventory release");
        }
        Ok(self.released_page_completed)
    }

    async fn refresh(&mut self) {
        let (total, lines) = server_log(&self.admin).await;
        let first = total.checked_sub(lines.len()).unwrap();
        assert!(
            (first..=total).contains(&self.next_record),
            "Mongo command log rotated before the authority witness could read it"
        );
        for line in &lines[self.next_record - first..] {
            self.observe(&serde_json::from_str(line.as_str().unwrap()).unwrap());
        }
        self.next_record = total;
    }

    fn observe(&mut self, record: &Value) {
        let Some(connection) = record.get("ctx").and_then(Value::as_str) else {
            return;
        };
        let attrs = &record["attr"];
        match record["id"].as_i64() {
            Some(CLIENT_METADATA) => {
                let client = match attrs["doc"]["application"]["name"].as_str() {
                    Some(APP) => AuthorityClient::Serving,
                    Some(CONTROL_APP) => AuthorityClient::Control,
                    _ => return,
                };
                self.clients.insert(connection.to_owned(), client);
            }
            Some(COMMAND_RECEIVED) => self.received(connection, attrs),
            Some(COMMAND_COMPLETED) => self.completed(connection, attrs),
            _ => (),
        }
    }

    fn received(&mut self, connection: &str, attrs: &Value) {
        // A native connection executes one command at a time. A new start
        // invalidates any previous candidate that lacked a successful completion.
        self.pending.remove(connection);
        if attrs["db"].as_str() != Some(self.database.as_str()) {
            return;
        }
        let command = &attrs["commandArgs"];
        if command["ping"].as_i64() == Some(1) {
            match command["comment"].as_str() {
                Some(HELD_MARKER) => {
                    assert!(!self.held_marker, "duplicate inventory hold marker");
                    self.held_marker = true;
                }
                Some(FLUSHED_MARKER) => {
                    assert!(self.held_marker && !self.flushed_marker);
                    self.flushed_marker = true;
                }
                _ => (),
            }
        }
        let Some(client) = self.clients.get(connection).copied() else {
            return;
        };
        if !is_scoped_page(command) {
            return;
        }
        if matches!(client, AuthorityClient::Serving) && !self.held_marker {
            self.early_start = true;
        }
        self.pending.insert(
            connection.to_owned(),
            StartedPage {
                client,
                command: page_identity(command),
                after_flush: self.flushed_marker,
            },
        );
    }

    fn completed(&mut self, connection: &str, attrs: &Value) {
        let Some(started) = self.pending.remove(connection) else {
            return;
        };
        let app = match started.client {
            AuthorityClient::Serving => APP,
            AuthorityClient::Control => CONTROL_APP,
        };
        if attrs["appName"].as_str() != Some(app)
            || attrs["ns"].as_str() != Some(self.namespace.as_str())
            || page_identity(&attrs["command"]) != started.command
            || !successful_page(attrs)
        {
            return;
        }
        match started.client {
            AuthorityClient::Control => self.control_completed = true,
            AuthorityClient::Serving if started.after_flush => self.released_page_completed = true,
            AuthorityClient::Serving => (),
        }
    }
}

async fn server_log(admin: &Database) -> (usize, Vec<Bson>) {
    let reply = admin.run_command(doc! {"getLog": "global"}).await.unwrap();
    let total = usize::try_from(number(reply.get("totalLinesWritten"))).unwrap();
    (total, reply.get_array("log").unwrap().clone())
}

fn is_scoped_page(command: &Value) -> bool {
    let Some(filter) = command["filter"].as_object() else {
        return false;
    };
    let cursor_fields = match filter.get("_id") {
        None => 0,
        Some(Value::Object(cursor))
            if cursor.len() == 1
                && cursor
                    .get("$gt")
                    .and_then(Value::as_str)
                    .is_some_and(|id| !id.is_empty()) =>
        {
            1
        }
        _ => return false,
    };
    let buckets = filter
        .get("shard_id")
        .and_then(Value::as_object)
        .filter(|scope| scope.len() == 1)
        .and_then(|scope| scope.get("$in"))
        .and_then(Value::as_array);
    command["find"].as_str() == Some("sandboxes")
        && command["sort"] == json!({"_id": 1})
        && command["limit"].as_i64() == Some(PAGE_LIMIT)
        && filter.len() == 2 + cursor_fields
        && filter.get("retained_sandbox_quarantine") == Some(&json!({"$exists": false}))
        && buckets.is_some_and(|buckets| {
            buckets.len() == usize::from(SHARD_BUCKET_COUNT)
                && buckets
                    .iter()
                    .zip(0..SHARD_BUCKET_COUNT)
                    .all(|(value, bucket)| value.as_i64() == Some(i64::from(bucket)))
        })
}

pub(super) fn successful_page(attrs: &Value) -> bool {
    is_scoped_page(&attrs["command"])
        && attrs["nreturned"]
            .as_i64()
            .is_some_and(|rows| (1..=PAGE_LIMIT).contains(&rows))
        && attrs.get("errCode").is_none()
        && attrs.get("exception").is_none()
}

fn page_identity(command: &Value) -> Value {
    json!({
        "find": command["find"], "filter": command["filter"],
        "sort": command["sort"], "limit": command["limit"], "lsid": command["lsid"],
    })
}
