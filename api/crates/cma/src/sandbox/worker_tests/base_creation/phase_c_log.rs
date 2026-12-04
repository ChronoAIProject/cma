//! The commands one observed Mongo client sent, grouped into transactions,
//! with the facts the Create Phase C roster tests assert about them.
use super::roster_fixtures::{binding_id, now_ms, slot_key, PinnedCreate};
use mongodb::bson::{Bson, Document};
use mongodb::error::{Error, ErrorKind, WriteFailure};
use mongodb::event::command::CommandEvent;
use std::sync::Mutex;

/// The parent field only a Create Phase C publication stages.
pub(super) const PUBLICATION_FIELD: &str = "op_create_publication_at";
pub(super) const WRITE_CONFLICT: i32 = 112;
pub(super) const WRITES: [&str; 3] = ["insert", "update", "findAndModify"];

/// One command a client sent, with its reply or failure code.
#[derive(Clone, Debug)]
pub(super) struct Sent {
    pub(super) request: i32,
    pub(super) name: String,
    pub(super) body: Document,
    pub(super) at_ms: i64,
    pub(super) reply: Option<Result<Document, Option<i32>>>,
}

impl Sent {
    pub(super) fn target(&self) -> Option<&str> {
        self.body.get_str(&self.name).ok()
    }

    pub(super) fn succeeded(&self) -> bool {
        matches!(&self.reply, Some(Ok(reply)) if ok(reply) && !reply.contains_key("writeErrors"))
    }

    pub(super) fn failed_with(&self, code: i32) -> bool {
        matches!(self.reply, Some(Err(Some(failed))) if failed == code)
    }

    /// The connection closed before any server reply.
    pub(super) fn lost_reply(&self) -> bool {
        matches!(self.reply, Some(Err(None)))
    }

    pub(super) fn is_write(&self) -> bool {
        WRITES.contains(&self.name.as_str())
    }

    /// The session and number of the transaction this command belongs to.
    pub(super) fn transaction(&self) -> Option<(Document, i64)> {
        match self.body.get_bool("autocommit") {
            Ok(false) => Some((
                self.body.get_document("lsid").ok()?.clone(),
                self.body.get_i64("txnNumber").ok()?,
            )),
            _ => None,
        }
    }

    /// The first wire command of a transaction, whatever it does next.
    pub(super) fn starts_transaction(&self) -> bool {
        matches!(self.body.get_bool("startTransaction"), Ok(true))
    }

    pub(super) fn touches_roster(&self) -> bool {
        matches!(
            self.target(),
            Some("agent_reuse_bindings" | "agents" | "worktrees")
        )
    }

    fn writes(&self, collection: &str, text: Option<&str>) -> bool {
        self.target() == Some(collection)
            && self.is_write()
            && self.succeeded()
            && text.is_none_or(|text| mentions(&Bson::Document(self.body.clone()), text))
    }
}

fn ok(reply: &Document) -> bool {
    matches!(
        reply.get("ok"),
        Some(Bson::Int32(1) | Bson::Int64(1)) | Some(Bson::Double(1.0))
    )
}

pub(super) fn mentions(value: &Bson, text: &str) -> bool {
    match value {
        Bson::String(value) => value == text,
        Bson::Document(document) => document.values().any(|value| mentions(value, text)),
        Bson::Array(values) => values.iter().any(|value| mentions(value, text)),
        _ => false,
    }
}

/// The original operation's identity as a guarded filter names it.
pub(super) struct Operation<'a> {
    pub(super) sandbox: &'a str,
    pub(super) op_id: &'a str,
    pub(super) fence: i64,
    pub(super) deadline: i64,
}

impl Operation<'_> {
    /// A full phase filter of this Sandbox under this exact operation.
    fn guards(&self, filter: &Document) -> bool {
        filter.get_str("_id").ok() == Some(self.sandbox)
            && filter.get_str("op_lease.op_id").ok() == Some(self.op_id)
            && filter.get_i64("op_lease.op_fence").ok() == Some(self.fence)
            && filter.get_i64("op_lease.deadline_at_ms").ok() == Some(self.deadline)
            && filter.contains_key("op_lease.owner_member")
            && filter.contains_key("op_lease.phase")
    }

    /// The live incumbent's guarded confirmation read: a plain majority
    /// find under the full phase filter, outside any transaction.
    pub(super) fn confirms(&self, sent: &Sent) -> bool {
        sent.name == "find"
            && sent.target() == Some("sandboxes")
            && sent.transaction().is_none()
            && sent
                .body
                .get_document("filter")
                .is_ok_and(|filter| self.guards(filter))
    }

    /// The expired-lease claim: a transactional read of this operation that
    /// also requires its exact lease to have lapsed.
    pub(super) fn claims_expired(&self, sent: &Sent) -> bool {
        sent.name == "find"
            && sent.target() == Some("sandboxes")
            && sent.transaction().is_some()
            && sent.body.get_document("filter").is_ok_and(|filter| {
                self.guards(filter)
                    && filter
                        .get_document("op_lease.lease_until_ms")
                        .is_ok_and(|lease| lease.contains_key("$lte"))
            })
    }
}

/// The single row a read returned, if exactly one.
pub(super) fn one_row(sent: &Sent) -> bool {
    let Some(Ok(reply)) = &sent.reply else {
        return false;
    };
    let batch = reply
        .get_document("cursor")
        .and_then(|cursor| cursor.get_array("firstBatch"));
    ok(reply) && batch.is_ok_and(|batch| batch.len() == 1)
}

/// The command stages the Active publication: a `$set` of the publication
/// field with the Active status. A failed Create's terminal sets it too.
pub(super) fn sets_key(value: &Bson) -> bool {
    match value {
        Bson::Document(document) => document.iter().any(|(name, value)| {
            (name == "$set"
                && matches!(value, Bson::Document(set) if set.contains_key(PUBLICATION_FIELD)
                    && set.get_str("status").ok() == Some("active")))
                || sets_key(value)
        }),
        Bson::Array(values) => values.iter().any(sets_key),
        _ => false,
    }
}

/// The first string value of `name` anywhere in `row`.
fn field(row: &Document, name: &str) -> Option<String> {
    row.iter().find_map(|(key, value)| match value {
        Bson::String(text) if key == name => Some(text.clone()),
        Bson::Document(inner) => field(inner, name),
        _ => None,
    })
}

fn code(error: &Error) -> Option<i32> {
    match error.kind.as_ref() {
        ErrorKind::Command(command) => Some(command.code),
        ErrorKind::Write(WriteFailure::WriteError(write)) => Some(write.code),
        _ => None,
    }
}

pub(super) fn record(log: &Mutex<Vec<Sent>>, event: &CommandEvent) {
    let mut log = log.lock().unwrap();
    let mut reply = |request: i32, outcome| {
        if let Some(sent) = log.iter_mut().rev().find(|sent| sent.request == request) {
            sent.reply = Some(outcome);
        }
    };
    if let CommandEvent::Succeeded(event) = event {
        reply(event.request_id, Ok(event.reply.clone()));
    } else if let CommandEvent::Failed(event) = event {
        reply(event.request_id, Err(code(&event.failure)));
    } else if let CommandEvent::Started(event) = event {
        log.push(Sent {
            request: event.request_id,
            name: event.command_name.clone(),
            body: event.command.clone(),
            at_ms: now_ms(),
            reply: None,
        });
    }
}

/// One transaction of a client: its session, number and commands in order.
#[derive(Clone, Debug)]
pub(super) struct Attempt {
    pub(super) lsid: Document,
    pub(super) txn: i64,
    pub(super) sent: Vec<Sent>,
}

impl Attempt {
    pub(super) fn injected_conflict(&self) -> bool {
        self.sent
            .iter()
            .any(|sent| sent.failed_with(WRITE_CONFLICT))
    }

    /// Slot 0's reuse-binding read in this transaction found no other
    /// admission, then its Agent and the exact Worktree that Agent occupies,
    /// in the Create's Workspace, staged, all before slot 1's refusing read.
    /// A pinned slot records no binding of its own.
    pub(super) fn slot_zero_staged(&self, create: &PinnedCreate) -> bool {
        let binding = binding_id(create.sandbox.owner.as_str(), &slot_key(create, 0));
        let key = slot_key(create, 0);
        let refusal = self.slot_one_refusal(create).map(|sent| sent.request);
        let before = |sent: &&Sent| refusal.is_none_or(|at| sent.request < at);
        let staged = || self.sent.iter().filter(before);
        let clear = |sent: &Sent| {
            sent.name == "find"
                && sent.target() == Some("agent_reuse_bindings")
                && mentions(&Bson::Document(sent.body.clone()), &binding)
                && matches!(&sent.reply, Some(Ok(reply)) if reply
                    .get_document("cursor")
                    .and_then(|cursor| cursor.get_array("firstBatch"))
                    .is_ok_and(|batch| batch.is_empty()))
        };
        let agent = staged()
            .filter(|sent| sent.writes("agents", Some(&key)))
            .flat_map(|sent| sent.body.get_array("documents").into_iter().flatten())
            .filter_map(Bson::as_document)
            .find(|row| row.get_str("creation_key").ok() == Some(key.as_str()))
            .and_then(|row| field(row, "worktree_id"));
        let Some(worktree) = agent else {
            return false;
        };
        let exact = |sent: &&Sent| {
            sent.writes("worktrees", Some(&worktree))
                && mentions(&Bson::Document(sent.body.clone()), &create.workspace)
                && mentions(
                    &Bson::Document(sent.body.clone()),
                    create.sandbox.id.as_str(),
                )
        };
        let worktrees = staged()
            .filter(|sent| sent.writes("worktrees", None))
            .collect::<Vec<_>>();
        staged().any(clear) && !worktrees.is_empty() && worktrees.iter().all(exact)
    }

    /// When slot 1's refusing read was sent: the exact refusal of this
    /// transaction, never another attempt's start.
    pub(super) fn refused_at_ms(&self, create: &PinnedCreate) -> Option<i64> {
        self.slot_one_refusal(create).map(|sent| sent.at_ms)
    }

    /// This transaction read slot 1's binding held by another admission.
    pub(super) fn refused_slot_one(&self, create: &PinnedCreate) -> bool {
        self.slot_one_refusal(create).is_some()
    }

    fn slot_one_refusal(&self, create: &PinnedCreate) -> Option<&Sent> {
        let binding = binding_id(create.sandbox.owner.as_str(), &slot_key(create, 1));
        self.sent.iter().find(|sent| {
            sent.name == "find"
                && sent.target() == Some("agent_reuse_bindings")
                && mentions(&Bson::Document(sent.body.clone()), &binding)
                && matches!(&sent.reply, Some(Ok(reply)) if mentions(
                    &Bson::Document(reply.clone()), &"0".repeat(64)))
        })
    }

    pub(super) fn aborts(&self) -> Vec<&Sent> {
        let aborts = self.sent.iter();
        aborts
            .filter(|sent| sent.name == "abortTransaction")
            .collect()
    }

    /// The first abort of this transaction was acknowledged by the server.
    pub(super) fn abort_confirmed(&self) -> bool {
        self.aborts().first().is_some_and(|abort| abort.succeeded())
    }

    /// Every abort this transaction sent lost its connection without a
    /// reply: the server never acknowledged the abort.
    pub(super) fn aborts_unacknowledged(&self) -> bool {
        let aborts = self.aborts();
        !aborts.is_empty() && aborts.iter().all(|abort| abort.lost_reply())
    }

    pub(super) fn commit_sent(&self) -> bool {
        self.sent
            .iter()
            .any(|sent| sent.name == "commitTransaction")
    }

    /// Creation keys of the Agents this transaction inserted.
    pub(super) fn agent_keys(&self) -> Vec<String> {
        let inserts = self.sent.iter().filter(|sent| sent.writes("agents", None));
        inserts
            .flat_map(|sent| sent.body.get_array("documents").into_iter().flatten())
            .filter_map(|row| Some(row.as_document()?.get_str("creation_key").ok()?.to_owned()))
            .collect()
    }
}
