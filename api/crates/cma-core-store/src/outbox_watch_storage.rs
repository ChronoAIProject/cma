//! Queries and writes of the late mint watch. A watch is a field of its settled debt row.

use std::collections::BTreeSet;

use cma_types::OutboxStatus;
use mongodb::{
    bson::{doc, Bson, Document},
    options::ReturnDocument,
    ClientSession, Collection,
};

use crate::outbox_debt_storage::WriterError;

/// A watch as the caller read it. Its claim is compared with the stored one exactly.
#[derive(Clone, Copy)]
pub struct ReadWatch<'a> {
    pub debt_key: &'a str,
    pub sandbox_id: &'a str,
    pub owner_id: &'a str,
    pub shard_id: u16,
    pub attempts: i64,
    pub next_patrol_at_ms: i64,
    pub stored_claim: Option<&'a Bson>,
    pub stored_claim_revision: Option<&'a Bson>,
}

/// The claim that a write holds.
#[derive(Clone, Copy)]
pub struct WatchClaim<'a> {
    pub debt_key: &'a str,
    pub member: &'a str,
    pub revision: i64,
    pub lease_until_ms: i64,
}

/// What the end of one patrol writes.
#[derive(Debug, Clone, PartialEq)]
pub enum WatchFinish {
    Revoked {
        targets: Bson,
        revoked_keys: Vec<String>,
        /// One target ended without a key, so the horizon must have passed.
        after_horizon: bool,
    },
    Rescheduled {
        /// Nothing keeps the targets that the claim has written already.
        targets: Option<Bson>,
        next_patrol_at_ms: i64,
        last_error: Option<&'static str>,
    },
    Exhausted {
        targets: Bson,
    },
}

/// One stored row and whether its watch is closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchedRow {
    pub debt_key: String,
    pub closed: bool,
}

/// The rows of one owner, and the rows that one of them names but that are not among them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OwnerWatches {
    pub rows: Vec<WatchedRow>,
    pub companions: Vec<WatchedRow>,
}

/// The debt rows, as far as their watches are read and written.
#[derive(Clone, Copy)]
pub struct WatchRows<'a> {
    pub debts: &'a Collection<Document>,
}

// formal: blocked — Encode the stored conditions under which another member may take the watch. | MongoDB filter | The server evaluates the condition. | outbox_watch_storage::a_claim_compares_the_whole_stored_watch
fn claim_available(now: Bson) -> Document {
    let revision = "$late_mint_watch.claim_revision";
    let attempts = "$late_mint_watch.attempts";
    let member = "$late_mint_watch.claim.member";
    let lease_until = "$late_mint_watch.claim.lease_until_ms";
    let valid_revision = doc! {"$and": [
        {"$in": [{"$type": revision}, ["int", "long"]]},
        {"$gt": [revision, 0_i64]},
        {"$lt": [revision, i64::MAX]},
    ]};
    let initial_revision = doc! {"$and": [
        {"$eq": [{"$type": revision}, "missing"]},
        {"$in": [{"$type": attempts}, ["int", "long"]]},
        {"$eq": [attempts, 0_i64]},
    ]};
    // A member has at least one visible character and no control character.
    let valid_member = doc! {"$cond": [
        {"$eq": [{"$type": member}, "string"]},
        {"$regexMatch": {"input": member, "regex": r"\A\p{Z}*[^\p{Cc}\p{Z}][^\p{Cc}]*\z"}},
        false,
    ]};
    doc! {"$or": [
        {"$and": [
            {"$eq": [{"$type": "$late_mint_watch.claim"}, "missing"]},
            {"$or": [initial_revision, valid_revision.clone()]},
        ]},
        {"$and": [
            {"$eq": [{"$type": "$late_mint_watch.claim"}, "object"]},
            valid_revision,
            valid_member,
            {"$in": [{"$type": lease_until}, ["int", "long"]]},
            {"$gt": [lease_until, 0_i64]},
            {"$lte": [lease_until, now]},
        ]},
    ]}
}

// formal: no decision — Compare one stored field with the value that was read, or ask for its absence.
fn exact_field(path: &str, value: Option<&Bson>) -> Document {
    value.map_or_else(
        || doc! {"$eq": [{"$type": path}, "missing"]},
        |stored| doc! {"$eq": [path, {"$literal": stored.clone()}]},
    )
}

// formal: no decision — The claim still lives by the clock of the server.
fn claim_lives() -> Document {
    doc! {"$gt": ["$late_mint_watch.claim.lease_until_ms", {"$toLong": "$$NOW"}]}
}

// formal: blocked — Name the settled row and every field of the claim that the write holds. | MongoDB filter | The server evaluates the condition. | outbox_watch_storage::each_end_of_a_patrol_writes_its_own_fields
fn held_claim(claim: WatchClaim<'_>) -> Document {
    doc! {
        "_id": claim.debt_key,
        "status": OutboxStatus::Settled.as_str(),
        "late_mint_watch.status": "active",
        "late_mint_watch.claim_revision": claim.revision,
        "late_mint_watch.claim.member": claim.member,
        "late_mint_watch.claim.lease_until_ms": claim.lease_until_ms,
        "$expr": claim_lives(),
    }
}

/// Rows whose watch is closed, for a deletion of many rows. The caller has read and checked each
/// watch before. This condition makes the deletion ask once more.
// formal: blocked — Encode the stored evidence of a closed watch. | MongoDB filter | The server evaluates the condition. | outbox_watch_storage::only_a_closed_watch_may_be_deleted
pub fn closed_watch_filter() -> Document {
    doc! {"$or": [
        {"late_mint_watch": {"$exists": false}},
        {
            "late_mint_watch.status": "revoked",
            "late_mint_watch.claim": {"$exists": false},
            "$expr": {"$and": [
                {"$in": [{"$type": "$late_mint_watch.created_at_ms"}, ["int", "long"]]},
                {"$in": [{"$type": "$late_mint_watch.expires_at_ms"}, ["int", "long"]]},
                {"$in": [{"$type": "$late_mint_watch.revoked_at_ms"}, ["int", "long"]]},
                {"$gt": ["$late_mint_watch.expires_at_ms", "$late_mint_watch.created_at_ms"]},
                {"$gte": ["$late_mint_watch.revoked_at_ms", "$late_mint_watch.created_at_ms"]},
                {"$isArray": "$late_mint_watch.revoked_keys"},
                {"$gt": [{"$size": "$late_mint_watch.revoked_keys"}, 0]},
            ]},
        },
        {
            "late_mint_watch.status": "exhausted",
            "late_mint_watch.claim": {"$exists": false},
            "$expr": {"$and": [
                {"$in": [{"$type": "$late_mint_watch.created_at_ms"}, ["int", "long"]]},
                {"$in": [{"$type": "$late_mint_watch.expires_at_ms"}, ["int", "long"]]},
                {"$in": [{"$type": "$late_mint_watch.exhausted_at_ms"}, ["int", "long"]]},
                {"$gt": ["$late_mint_watch.expires_at_ms", "$late_mint_watch.created_at_ms"]},
                {"$gte": ["$late_mint_watch.exhausted_at_ms", "$late_mint_watch.expires_at_ms"]},
            ]},
        },
    ]}
}

impl WatchRows<'_> {
    /// Give every due watch of these shards to the caller, in the order of their patrol.
    // formal: blocked — Read one page of settled rows whose watch is due and free. | MongoDB driver | The server evaluates the filter and keeps the order. | outbox_watch_storage::due_watches_are_read_in_the_order_of_their_patrol
    pub async fn each_due(
        &self,
        shards: &[u16],
        now_ms: i64,
        limit: u16,
        mut due: impl FnMut(Document),
    ) -> Result<(), WriterError> {
        let shards: Vec<i32> = shards.iter().map(|shard| i32::from(*shard)).collect();
        let filter = doc! {
            "status": OutboxStatus::Settled.as_str(),
            "shard_id": {"$in": shards},
            "late_mint_watch.status": "active",
            "late_mint_watch.next_patrol_at_ms": {"$lte": now_ms},
            "$expr": claim_available(Bson::Int64(now_ms)),
        };
        let mut cursor = self
            .debts
            .find(filter)
            .sort(doc! {"late_mint_watch.next_patrol_at_ms": 1, "_id": 1})
            .limit(i64::from(limit))
            .await?;
        while cursor.advance().await? {
            due(cursor.deserialize_current()?);
        }
        Ok(())
    }

    /// Take a free watch that is still the one the caller read. Says whether the server wrote it.
    // formal: blocked — Compare the whole read watch and write the next claim in one command. | MongoDB driver | The server evaluates the filter and its clock. | outbox_watch_storage::a_claim_compares_the_whole_stored_watch
    pub async fn claim(
        &self,
        watch: ReadWatch<'_>,
        claim: WatchClaim<'_>,
    ) -> Result<bool, WriterError> {
        let filter = doc! {
            "_id": watch.debt_key,
            "sandbox_id": watch.sandbox_id,
            "owner_id": watch.owner_id,
            "shard_id": i32::from(watch.shard_id),
            "status": OutboxStatus::Settled.as_str(),
            "late_mint_watch.status": "active",
            "late_mint_watch.attempts": watch.attempts,
            "late_mint_watch.next_patrol_at_ms": watch.next_patrol_at_ms,
            "$expr": {"$and": [
                {"$gt": [claim.lease_until_ms, {"$toLong": "$$NOW"}]},
                {"$lte": ["$late_mint_watch.next_patrol_at_ms", {"$toLong": "$$NOW"}]},
                claim_available(Bson::Document(doc! {"$toLong": "$$NOW"})),
                exact_field("$late_mint_watch.claim", watch.stored_claim),
                exact_field("$late_mint_watch.claim_revision", watch.stored_claim_revision),
            ]},
        };
        let update = doc! {"$set": {
            "late_mint_watch.claim_revision": claim.revision,
            "late_mint_watch.claim": {
                "member": claim.member,
                "lease_until_ms": claim.lease_until_ms,
            },
        }};
        let claimed = self
            .debts
            .find_one_and_update(filter, update)
            .return_document(ReturnDocument::After)
            .await?;
        Ok(claimed.is_some())
    }

    /// Write the targets with their observed keys under the held claim, and say how many rows matched.
    // formal: blocked — Replace only the targets, under the held claim. | MongoDB driver | The server evaluates the filter and its clock. | outbox_watch_storage::each_end_of_a_patrol_writes_its_own_fields
    pub async fn write_targets(
        &self,
        claim: WatchClaim<'_>,
        targets: Bson,
    ) -> Result<u64, WriterError> {
        let update = doc! {"$set": {"late_mint_watch.targets": targets}};
        let changed = self.debts.update_one(held_claim(claim), update).await?;
        Ok(changed.matched_count)
    }

    /// Write the end of a patrol under the held claim, and say how many rows matched.
    // formal: blocked — Send the encoded end of a patrol. | MongoDB driver | The server evaluates the filter and its clock. | outbox_watch_storage::each_end_of_a_patrol_writes_its_own_fields
    pub async fn finish(
        &self,
        claim: WatchClaim<'_>,
        finish: WatchFinish,
        now_ms: i64,
    ) -> Result<u64, WriterError> {
        let (filter, update) = finish_write(claim, finish, now_ms);
        Ok(self.debts.update_one(filter, update).await?.matched_count)
    }

    /// Read every debt of an owner, and each row that one of them names but the owner's list lacks.
    // formal: blocked — Read the rows, then each missing companion once in the order of its key, on the caller's session. | MongoDB driver | The links are stored text. A row without a readable key ends the scan. | outbox_watch_storage::an_owner_brings_every_linked_row_once
    pub async fn of_owner(
        &self,
        session: &mut ClientSession,
        owner: &str,
        closed: fn(&Document) -> bool,
    ) -> Result<OwnerWatches, WriterError> {
        let mut cursor = self
            .debts
            .find(doc! {"owner_id": owner})
            .session(&mut *session)
            .await?;
        let mut watches = OwnerWatches::default();
        let (mut seen, mut linked) = (BTreeSet::new(), BTreeSet::new());
        while let Some(row) = cursor.next(&mut *session).await.transpose()? {
            let id = row.get_str("_id");
            let id = id.map_err(|_| WriterError::Invalid("stored string"))?;
            seen.insert(id.to_owned());
            linked.extend(linked_keys(&row));
            watches.rows.push(WatchedRow {
                debt_key: id.to_owned(),
                closed: closed(&row),
            });
        }
        for key in linked.difference(&seen) {
            let companion = self
                .debts
                .find_one(doc! {"_id": key})
                .session(&mut *session)
                .await?;
            watches.companions.extend(companion.map(|row| WatchedRow {
                debt_key: key.clone(),
                closed: closed(&row),
            }));
        }
        Ok(watches)
    }
}

// formal: blocked — Encode the fields of each end. Every end releases the claim and counts the attempt. | BSON document | The stored document is outside the proof. | outbox_watch_storage::each_end_of_a_patrol_writes_its_own_fields
fn finish_write(claim: WatchClaim<'_>, finish: WatchFinish, now_ms: i64) -> (Document, Document) {
    let mut filter = held_claim(claim);
    let mut set = Document::new();
    let mut unset = doc! {"late_mint_watch.claim": ""};
    let after_horizon = match finish {
        WatchFinish::Revoked {
            targets,
            revoked_keys,
            after_horizon,
        } => {
            set.insert("late_mint_watch.targets", targets);
            set.insert("late_mint_watch.status", "revoked");
            set.insert("late_mint_watch.revoked_at_ms", now_ms);
            set.insert("late_mint_watch.revoked_keys", revoked_keys);
            unset.insert("late_mint_watch.last_error", "");
            after_horizon
        }
        WatchFinish::Rescheduled {
            targets,
            next_patrol_at_ms,
            last_error,
        } => {
            if let Some(targets) = targets {
                set.insert("late_mint_watch.targets", targets);
            }
            set.insert("late_mint_watch.next_patrol_at_ms", next_patrol_at_ms);
            match last_error {
                Some(error) => set.insert("late_mint_watch.last_error", error),
                None => unset.insert("late_mint_watch.last_error", ""),
            };
            false
        }
        WatchFinish::Exhausted { targets } => {
            set.insert("late_mint_watch.targets", targets);
            set.insert("late_mint_watch.status", "exhausted");
            set.insert("late_mint_watch.exhausted_at_ms", now_ms);
            unset.insert("late_mint_watch.last_error", "");
            true
        }
    };
    if after_horizon {
        let ended = doc! {"$and": [
            claim_lives(),
            {"$in": [{"$type": "$late_mint_watch.expires_at_ms"}, ["int", "long"]]},
            {"$lte": ["$late_mint_watch.expires_at_ms", now_ms]},
        ]};
        filter.insert("$expr", ended);
    }
    let update = doc! {
        "$set": set,
        "$unset": unset,
        "$inc": {"late_mint_watch.attempts": 1_i64},
    };
    (filter, update)
}

// formal: no decision — Copy the three keys by which a row names another one.
fn linked_keys(row: &Document) -> Vec<String> {
    let of = |field: &str, key: &str| row.get_document(field).ok()?.get_str(key).ok();
    [
        row.get_str("source_guard").ok(),
        of("retirement_successor", "key"),
        of("guard_resolution", "successor_key"),
    ]
    .into_iter()
    .flatten()
    .map(str::to_owned)
    .collect()
}
