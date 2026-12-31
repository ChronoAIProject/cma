//! Claim an operation for one member, and take it over from a member whose process has ended.
use super::{rules::*, OperationError, OperationFields, ReadFields};
use crate::DOCUMENT_SCHEMA_VERSION;
use futures_util::TryStreamExt;
use layer2_core::StoreError;
use mongodb::{
    bson::{doc, Bson, Document},
    options::{ReadConcern, ReadPreference, ReturnDocument},
    ClientSession, Collection,
};
use serde::de::DeserializeOwned;
use std::time::Duration;

/// Renewable claims advance a durable fence on every acquisition. A
/// crashed worker becomes eligible for periodic discovery after this bound.
pub const LEASE: Duration = Duration::from_secs(5);
pub const DISCOVERY_BATCH: usize = 16;
const TARGET: &str = "cma::store::agent_lifecycle_operations::custody";

/// The claim of a member that has ended, exactly as it was read.
#[derive(Debug)]
pub struct LifecycleTakeover {
    pub id: String,
    pub holder: String,
    pub shard_id: Option<u16>,
    status: String,
    fence: i64,
    token: String,
}

/// The operations and the members of one application.
pub struct OperationClaims<'a, R: Send + Sync> {
    pub operations: &'a Collection<R>,
    pub fields: ReadFields<R>,
    pub members: Collection<Document>,
    /// Match only a member whose process was confirmed as ended.
    pub ended: Document,
}

/// Which operations a worker asks for.
#[derive(Clone, Copy, Debug)]
pub struct LostClaims<'a> {
    pub live_members: &'a [String],
    pub buckets: &'a [u16],
    pub include_unsharded: bool,
}

// formal: blocked — Report a claim that does not name its own holder and fence. | Rust String | One fixed text. | lifecycle_claims::a_takeover_names_its_exact_claim
fn invalid_claim() -> StoreError {
    StoreError::Malformed("invalid member-owned lifecycle claim".into())
}

// formal: blocked — Read the holder and the fence of a stored claim. | BSON getters | Both must be present with their own type. | lifecycle_claims::a_takeover_names_its_exact_claim
fn stored_claim(claim: Option<&Document>) -> Option<(&str, i64)> {
    let claim = claim?;
    Some((
        claim.get_str("holder").ok()?,
        claim.get_i64("op_fence").ok()?,
    ))
}

// formal: core — Name the claim to take over only when its token agrees with its holder and fence. | BSON getters and standard text formatting | Write the expected token from the two stored fields and compare it. | agent_lifecycle_operations::rules::takeover_claim
pub fn takeover(record: OperationFields<'_>) -> Result<LifecycleTakeover, StoreError> {
    let (holder, fence) = stored_claim(record.claim).ok_or_else(invalid_claim)?;
    let token = record.lease_token.ok_or_else(invalid_claim)?;
    if !takeover_claim(fence, token, &format!("claim:{holder}:{fence}")) {
        return Err(invalid_claim());
    }
    Ok(LifecycleTakeover {
        id: record.id.into(),
        holder: holder.into(),
        shard_id: record.shard_id,
        status: record.status.into(),
        fence,
        token: token.into(),
    })
}

/// Whether the operation is claimed under this token. `named` is the holder and the fence of the token.
// formal: core — Accept a token only when the operation stores it with the same holder and fence. | BSON getters | Compare the stored text first. | agent_lifecycle_operations::rules::claim_held
pub fn holds_claim(record: OperationFields<'_>, token: &str, named: Option<(&str, i64)>) -> bool {
    let same_token = record.lease_token == Some(token);
    claim_held(named, same_token, stored_claim(record.claim))
}

// formal: blocked — Match an operation only while its claim is unchanged. | BSON document | Status, claim and token are copied, and a missing one is matched as null. | lifecycle_claims::a_snapshot_matches_the_unchanged_claim
pub fn claim_snapshot(record: OperationFields<'_>) -> Document {
    doc! {
        "status": record.status,
        "op_lease": record.claim.cloned().map_or(Bson::Null, Bson::Document),
        "lease_token": record.lease_token.map_or(Bson::Null, Bson::from),
    }
}

/// Seal the outer claim in the transaction which admits fresh child work. The
/// operation may change hands while the new child is being planned. `claim`
/// matches the operation only while the token of the caller holds it.
// formal: core — Seal only the operation of this owner whose claim still lives. | MongoDB driver | One update under the live claim in the caller's transaction. | agent_lifecycle_operations::rules::claim_sealed
pub async fn seal_claim(
    operations: &Collection<Document>,
    mut claim: Document,
    owner: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    claim.insert("owner", owner);
    let sealed = operations
        .update_one(
            claim,
            doc! { "$inc": { "creation_publication_fence": 1_i64 } },
        )
        .session(session)
        .await?;
    Ok(claim_sealed(sealed.matched_count))
}

// Expression type checks require a scalar date. Query $type/null predicates
// traverse arrays, which must not turn a malformed lease into authority.
// formal: blocked — Match a date that is due or was never set. | BSON document | Every expression is fixed and only the field name is copied. | lifecycle_claims::each_scan_claims_its_own_operations
pub fn due_or_unset(field: &str) -> Document {
    let path = format!("${field}");
    doc! { "$or": [
        { "$in": [{ "$type": &path }, ["missing", "null"]] },
        { "$and": [
            { "$eq": [{ "$type": &path }, "date"] },
            { "$lte": [&path, "$$NOW"] },
        ] },
    ] }
}

/// Early takeover is reserved for incarnation-owned claims. Prior
/// versions' claims remain eligible through their stored expiry.
// formal: blocked — Match the operations of one scan. | BSON document | Decided by agent_lifecycle_operations::rules::claim_scope. Each scan has one fixed filter. | lifecycle_claims::each_scan_claims_its_own_operations
fn scope_filter(scope: ClaimScope) -> Document {
    match scope {
        ClaimScope::Connection => {
            doc! { "status": "waiting_for_connection", "$expr": due_or_unset("retry_at") }
        }
        ClaimScope::Work => doc! { "$or": [
            { "status": "queued", "$expr": due_or_unset("retry_at") },
            { "status": { "$in": ["running", "ready"] }, "$expr": due_or_unset("lease_expires_at") },
        ] },
    }
}

// formal: blocked — Match the claims of members that are not known as live, in the shards of this worker. | BSON document | Members, shards and the choice for operations without a shard are copied. | lifecycle_claims::only_the_claims_of_ended_members_are_found
fn lost_filter(asked: LostClaims<'_>) -> Document {
    let buckets: Vec<_> = asked.buckets.iter().copied().map(i32::from).collect();
    doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "status": { "$in": ["running", "ready"] },
        "op_lease.member_bound": true,
        "op_lease.holder": { "$type": "string", "$nin": asked.live_members },
        "$or": [{ "shard_id": { "$in": buckets } }, { "$and": [
            { "shard_id": Bson::Null },
            { "$expr": { "$literal": asked.include_unsharded } },
        ] }],
    }
}

// formal: blocked — Match the exact claim that was read. | BSON document | Status, shard, holder, fence and token are copied. | lifecycle_claims::a_takeover_replaces_only_the_claim_that_was_read
fn takeover_filter(previous: &LifecycleTakeover) -> Document {
    doc! {
        "status": &previous.status,
        "shard_id": previous.shard_id.map(i32::from),
        "op_lease.member_bound": true,
        "op_lease.holder": &previous.holder,
        "op_lease.op_fence": previous.fence,
        "lease_token": &previous.token,
    }
}

// formal: blocked — Give the operation to the new holder and count its fence. | BSON aggregation update | Decided by agent_lifecycle_operations::rules::fence_source. The holder is a literal and every other value comes from the server. | lifecycle_claims::a_claim_counts_attempts_and_fence
fn claim_update(member: &str, source: FenceSource) -> Vec<Document> {
    let prior = match source {
        FenceSource::Exact(fence) => Bson::Int64(fence),
        // Retained documents may lack a fence. Preserve their attempts as the
        // lower bound when importing them into the fenced claim protocol.
        FenceSource::Imported => Bson::Document(doc! { "$max": [
            { "$ifNull": ["$op_lease.op_fence", 0_i64] },
            { "$ifNull": ["$attempts", 0_i64] },
        ] }),
    };
    vec![
        doc! { "$set": {
            "attempts": { "$add": [{ "$ifNull": ["$attempts", 0_i64] }, 1_i64] },
            "op_lease": {
                "holder": { "$literal": member },
                "member_bound": true,
                "op_fence": { "$add": [prior, 1_i64] },
            },
        } },
        doc! { "$set": {
            "status": "running",
            "updated_at": "$$NOW",
            "lease_expires_at": { "$add": ["$$NOW", LEASE.as_millis() as i64] },
            "lease_token": { "$concat": ["claim:", { "$literal": member }, ":", { "$toString": "$op_lease.op_fence" }] },
            "connection": Bson::Null,
            "retry_at": Bson::Null,
        } },
    ]
}

impl<R: DeserializeOwned + Send + Sync + Unpin> OperationClaims<'_, R> {
    /// Claim one operation that waits for work, or for its connection.
    // formal: core — Claim an operation of the asked scan. | MongoDB driver | The server selects the operation and writes the claim in one step. | agent_lifecycle_operations::rules::claim_scope
    pub async fn claim_for_member(
        &self,
        id: &str,
        member: &str,
        connection_wait: bool,
    ) -> Result<Option<R>, OperationError> {
        let filter = scope_filter(claim_scope(connection_wait));
        self.claim_matching(id, member, filter, None).await
    }

    // formal: core — Search operations and members only while a holder is left. | MongoDB driver | Read the holders, then the members among them that have ended, then their operations. A claim that does not name itself is skipped with a warning. Also decided by agent_lifecycle_operations::rules::takeover_claim. | agent_lifecycle_operations::rules::holders_left
    pub async fn discover_lost_claims(
        &self,
        asked: LostClaims<'_>,
    ) -> Result<Vec<LifecycleTakeover>, OperationError> {
        let mut filter = lost_filter(asked);
        let holders = self
            .operations
            .distinct("op_lease.holder", filter.clone())
            .await?;
        if !holders_left(holders.len()) {
            return Ok(Vec::new());
        }
        let mut ended = self.ended.clone();
        ended.insert("_id", doc! { "$in": holders });
        let holders: Vec<String> = self
            .members
            .find(ended)
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await?
            .map_ok(|row| row.get_str("_id").ok().map(str::to_owned))
            .try_filter_map(|holder| async { Ok(holder) })
            .try_collect()
            .await?;
        if !holders_left(holders.len()) {
            return Ok(Vec::new());
        }
        filter.insert("op_lease.holder", doc! { "$in": holders });
        let mut rows = self
            .operations
            .find(filter)
            .sort(doc! { "created_at": 1, "_id": 1 })
            .limit(DISCOVERY_BATCH as i64)
            .await?;
        let mut candidates = Vec::new();
        while let Some(record) = rows.try_next().await? {
            match takeover((self.fields)(&record)) {
                Ok(candidate) => candidates.push(candidate),
                Err(error) => tracing::warn!(target: TARGET, %error,
                    "Ignoring malformed lifecycle takeover claim"),
            }
        }
        Ok(candidates)
    }

    /// Compare all of the terminated incarnation's custody even if its
    /// fallback lease is still live.
    // formal: core — Take the claim over only for another member and with a fence that can still be counted. | MongoDB driver and metrics | Read the ended member at the majority first. An unconfirmed end changes nothing. Also decided by agent_lifecycle_operations::rules::takeover_outcome. | agent_lifecycle_operations::rules::takeover_allowed
    pub async fn take_over(
        &self,
        previous: &LifecycleTakeover,
        successor: &str,
    ) -> Result<Option<R>, OperationError> {
        if !takeover_allowed(&previous.holder, successor, previous.fence) {
            return Err(invalid_claim().into());
        }
        let mut ended = self.ended.clone();
        ended.insert("_id", &previous.holder);
        let confirmed = self
            .members
            .find_one(ended)
            .projection(doc! { "_id": 1 })
            .selection_criteria(ReadPreference::Primary.into())
            .read_concern(ReadConcern::majority())
            .await?;
        if confirmed.is_none() {
            return Ok(None);
        }
        let filter = takeover_filter(previous);
        let claimed = self
            .claim_matching(&previous.id, successor, filter, Some(previous.fence))
            .await?;
        let outcome = takeover_outcome(claimed.is_some());
        metrics::counter!("cma_agent_lifecycle_takeover_total", "outcome" => outcome).increment(1);
        if claimed.is_some() {
            tracing::info!(target: TARGET, operation_id = %previous.id, previous_fence = previous.fence,
                "Took over Agent lifecycle after confirmed AM incarnation loss");
        }
        Ok(claimed)
    }

    // formal: core — Write a claim only for a named member, and count its fence from the stored one. | MongoDB driver | The server compares the filter and writes the claim in one step. Also decided by agent_lifecycle_operations::rules::fence_source. | agent_lifecycle_operations::rules::claim_member
    async fn claim_matching(
        &self,
        id: &str,
        member: &str,
        mut filter: Document,
        fence: Option<i64>,
    ) -> Result<Option<R>, OperationError> {
        if !claim_member(member.len()) {
            return Err(invalid_claim().into());
        }
        filter.insert("_id", id);
        filter.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
        let source = fence_source(fence);
        if matches!(source, FenceSource::Imported) {
            filter.insert("op_lease.op_fence", doc! { "$not": { "$gte": i64::MAX } });
        }
        Ok(self
            .operations
            .find_one_and_update(filter, claim_update(member, source))
            .return_document(ReturnDocument::After)
            .await?)
    }
}
