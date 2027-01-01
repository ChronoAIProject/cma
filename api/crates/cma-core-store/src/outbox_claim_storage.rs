//! Queries and writes of the claim on a pending debt.

use cma_types::OutboxStatus;
use mongodb::{
    bson::{doc, Bson, Document},
    options::{ReadConcern, ReadPreference, ReturnDocument},
    Collection, Cursor,
};

use crate::outbox_debt_storage::WriterError;
use crate::outbox_effect_match::{exact_field, restrict_effect};

/// A pending row as the member read it. The claim takes only the same row.
#[derive(Debug, Clone, Copy)]
pub struct ReadDebt<'a> {
    pub debt_key: &'a str,
    pub sandbox_id: &'a str,
    pub owner_id: &'a str,
    pub shard_id: u16,
    pub kind: &'a str,
    pub attempts: i64,
    pub next_attempt_at_ms: i64,
    pub stored_fence: Option<&'a Bson>,
    pub stored_claim: Option<&'a Bson>,
    pub stored_claim_revision: Option<&'a Bson>,
    pub stored_effect: &'a Document,
    pub effect_fields: &'a [&'a str],
}

/// How long the claim lasts, and the former holder whose process has ended.
#[derive(Debug, Clone, Copy)]
pub struct ClaimTime<'a> {
    pub expires_at_ms: i64,
    pub ended_holder: Option<&'a str>,
}

/// The claim that a member writes.
#[derive(Debug, Clone, Copy)]
pub struct DebtClaim<'a> {
    pub member: &'a str,
    pub revision: i64,
    pub invalid_metadata: bool,
}

/// The debt rows with the members of the service. `ended` is the condition under which the
/// process of a member has ended.
#[derive(Clone, Copy)]
pub struct ClaimRows<'a> {
    pub debts: &'a Collection<Document>,
    pub members: &'a Collection<Document>,
    pub ended: &'a Document,
}

/// Limit a filter to these shards.
// formal: no decision — Encode the shard numbers as they are stored.
pub fn shard_scope(shards: &[u16]) -> Document {
    let shards: Vec<i32> = shards.iter().map(|shard| i32::from(*shard)).collect();
    doc! {"shard_id": {"$in": shards}}
}

// formal: blocked — Encode that no claim with a readable end is still live. | MongoDB filter | The server evaluates the condition. | outbox_claim_storage::due_debts_are_free_or_held_by_an_ended_member
fn claim_available(now: Bson) -> Document {
    doc! {"$or": [
        {"$not": [{"$in": [{"$type": "$claim.expires_at_ms"}, ["int", "long"]]}]},
        {"$lte": ["$claim.expires_at_ms", now]},
    ]}
}

// formal: blocked — Encode that the claim is free, or that its holder is one of those that have ended. | MongoDB filter | The server evaluates the condition. | outbox_claim_storage::due_debts_are_free_or_held_by_an_ended_member
fn due_filter(now_ms: i64, ended: &[String]) -> Document {
    let available = claim_available(Bson::Int64(now_ms));
    let claim = if ended.is_empty() {
        available
    } else {
        let ended: Vec<&str> = ended.iter().map(String::as_str).collect();
        doc! {"$or": [available, {"$in": ["$claim.member", ended]}]}
    };
    doc! {
        "status": OutboxStatus::Pending.as_str(),
        "next_attempt_at_ms": {"$lte": now_ms},
        "hold": {"$exists": false},
        "$expr": claim,
    }
}

// formal: blocked — Compare every field that the member read, and the time by the clock of the server. | MongoDB filter | The server evaluates the condition. | outbox_claim_storage::a_claim_compares_the_whole_read_debt
fn claim_filter(debt: ReadDebt<'_>, time: ClaimTime<'_>) -> Document {
    let now = || doc! {"$toLong": "$$NOW"};
    let available = claim_available(Bson::Document(now()));
    let claim = match time.ended_holder {
        Some(holder) => doc! {"$or": [
            available,
            {"$eq": ["$claim.member", {"$literal": holder}]},
        ]},
        None => available,
    };
    let mut filter = doc! {
        "_id": debt.debt_key,
        "sandbox_id": debt.sandbox_id,
        "owner_id": debt.owner_id,
        "shard_id": i32::from(debt.shard_id),
        "status": OutboxStatus::Pending.as_str(),
        "kind": debt.kind,
        "attempts": debt.attempts,
        "next_attempt_at_ms": debt.next_attempt_at_ms,
        "hold": {"$exists": false},
        "$expr": {"$and": [
            {"$gt": [time.expires_at_ms, now()]},
            {"$lte": ["$next_attempt_at_ms", now()]},
            claim,
            exact_field("$op_fence", debt.stored_fence),
            exact_field("$claim", debt.stored_claim),
            exact_field("$claim_revision", debt.stored_claim_revision),
        ]},
    };
    restrict_effect(&mut filter, debt.stored_effect, debt.effect_fields);
    filter
}

impl ClaimRows<'_> {
    /// The members that hold a live claim on a due debt of these shards and whose process has ended.
    // formal: blocked — Read the distinct holders, then those of them that have ended. | MongoDB driver | The server evaluates both conditions. | outbox_claim_storage::only_holders_of_due_debts_are_asked_whether_they_ended
    pub async fn ended_holders(
        &self,
        shards: &[u16],
        now_ms: i64,
    ) -> Result<Vec<String>, WriterError> {
        let mut filter = shard_scope(shards);
        filter.extend(doc! {
            "status": OutboxStatus::Pending.as_str(),
            "next_attempt_at_ms": {"$lte": now_ms},
            "hold": {"$exists": false},
            "claim.expires_at_ms": {"$gt": now_ms},
        });
        let holders = self.debts.distinct("claim.member", filter).await?;
        let named = |holder: &Bson| holder.as_str().is_some_and(|member| !member.is_empty());
        let holders: Vec<Bson> = holders.into_iter().filter(named).collect();
        let mut ended = Vec::new();
        if holders.is_empty() {
            return Ok(ended);
        }
        let mut filter = self.ended.clone();
        filter.insert("_id", doc! {"$in": holders});
        let mut members = self
            .members
            .find(filter)
            .projection(doc! {"_id": 1})
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await?;
        while members.advance().await? {
            let member = members.deserialize_current()?;
            ended.extend(member.get_str("_id").ok().map(str::to_owned));
        }
        Ok(ended)
    }

    /// Whether the process of this member has ended.
    // formal: blocked — Read the one named member under the given condition. | MongoDB driver | The server evaluates the condition. | outbox_claim_storage::only_holders_of_due_debts_are_asked_whether_they_ended
    pub async fn ended_holder(&self, member: &str) -> Result<bool, WriterError> {
        let mut filter = self.ended.clone();
        filter.insert("_id", member);
        let ended = self
            .members
            .find_one(filter)
            .projection(doc! {"_id": 1})
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await?;
        Ok(ended.is_some())
    }

    /// One page of due debts of these shards, in the order of their next attempt.
    // formal: blocked — Read the free debts and those of the ended holders. | MongoDB driver | The server evaluates the filter and keeps the order. | outbox_claim_storage::due_debts_are_free_or_held_by_an_ended_member
    pub async fn due(
        &self,
        shards: &[u16],
        now_ms: i64,
        ended: &[String],
        limit: u16,
    ) -> Result<Cursor<Document>, WriterError> {
        let mut filter = shard_scope(shards);
        filter.extend(due_filter(now_ms, ended));
        Ok(self
            .debts
            .find(filter)
            .sort(doc! {"next_attempt_at_ms": 1, "_id": 1})
            .limit(i64::from(limit))
            .await?)
    }

    /// Close a debt whose counters cannot rise, and say how many rows matched.
    // formal: blocked — Compare the whole read debt and close it in one command. | MongoDB driver | The server evaluates the filter and its clock. | outbox_claim_storage::an_exhausted_debt_is_closed_without_a_claim
    pub async fn isolate(
        &self,
        debt: ReadDebt<'_>,
        time: ClaimTime<'_>,
        error: &str,
    ) -> Result<u64, WriterError> {
        let closed = OutboxStatus::DeadLetter.as_str();
        let update = doc! {
            "$set": {"status": closed, "last_error": error},
            "$unset": {"claim": ""},
        };
        let changed = self.debts.update_one(claim_filter(debt, time), update);
        Ok(changed.await?.matched_count)
    }

    /// Take a debt that is still the one the member read, and return it as it is now stored.
    // formal: blocked — Compare the whole read debt and write the next claim in one command. | MongoDB driver | The server evaluates the filter and its clock. | outbox_claim_storage::a_claim_compares_the_whole_read_debt
    pub async fn claim(
        &self,
        debt: ReadDebt<'_>,
        time: ClaimTime<'_>,
        claim: DebtClaim<'_>,
    ) -> Result<Option<Document>, WriterError> {
        let update = doc! {"$set": {
            "claim_revision": claim.revision,
            "claim": {
                "member": claim.member,
                "expires_at_ms": time.expires_at_ms,
                "invalid_metadata": claim.invalid_metadata,
            },
        }};
        Ok(self
            .debts
            .find_one_and_update(claim_filter(debt, time), update)
            .return_document(ReturnDocument::After)
            .await?)
    }
}

/// The number and the age of the debts of these shards, by kind and status.
// formal: blocked — Group the debts by kind and status. | MongoDB driver | The server evaluates the pipeline. | outbox_claim_storage::an_inventory_counts_by_kind_and_status
pub async fn debt_inventory(
    debts: &Collection<Document>,
    shards: &[u16],
    statuses: &[&str],
) -> Result<Cursor<Document>, WriterError> {
    let mut scope = shard_scope(shards);
    scope.insert("status", doc! {"$in": statuses});
    Ok(debts
        .aggregate([
            doc! {"$match": scope},
            doc! {"$group": {
                "_id": {"kind": "$kind", "status": "$status"},
                "count": {"$sum": 1_i64},
                "oldest_created_at_ms": {"$min": "$created_at_ms"},
            }},
        ])
        .await?)
}
