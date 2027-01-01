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

/// A comparison of two numbers ignores their type, also inside a document, so each part has its own test.
// formal: blocked — Require the stored type of a value, and for a document the type of each part too. | MongoDB aggregation expression | The server names both types. | lifecycle_claims::a_claim_inside_a_list_is_never_replaced
fn type_terms(path: &str, value: &Bson) -> Vec<Document> {
    let stored = doc! { "$type": format!("${path}") };
    let mut terms = vec![doc! { "$eq": [stored, { "$type": { "$literal": value.clone() } }] }];
    if let Bson::Document(parts) = value {
        for (name, part) in parts {
            terms.extend(type_terms(&format!("{path}.{name}"), part));
        }
    }
    terms
}

/// Compare every field with the whole stored value too. The plain fields keep the index, but they
/// would also match a list that holds the value, and a number of another type.
// formal: blocked — Require the exact value of each field, and for null a field that is missing or null. | MongoDB aggregation expression | The three forms are the absent value, the shard number, which is read from either integer type, and every other value with its own type. | lifecycle_claims::a_claim_inside_a_list_is_never_replaced
fn exact_filter(mut fields: Document) -> Document {
    let mut terms = Vec::new();
    for (name, value) in &fields {
        let field = format!("${name}");
        let kinds = match value {
            Bson::Null => {
                terms.push(doc! { "$in": [{ "$type": field }, ["missing", "null"]] });
                continue;
            }
            Bson::Int32(_) => vec![doc! { "$in": [{ "$type": &field }, ["int", "long"]] }],
            _ => type_terms(name, value),
        };
        terms.extend(kinds);
        terms.push(doc! { "$eq": [field, { "$literal": value.clone() }] });
    }
    fields.insert("$expr", doc! { "$and": terms });
    fields
}

/// Name the owner of a claim in the same condition, as a plain field and as the whole stored value.
// formal: blocked — Add the owner to the condition of a claim. | MongoDB filter | Every condition of the claim stays, and the owner must be the text itself. | lifecycle_claims::a_seal_needs_the_live_claim_of_its_owner
pub fn owned_claim(mut claim: Document, owner: &str) -> Document {
    let live = claim.remove("$expr").unwrap_or(Bson::Boolean(true));
    claim.insert("owner", owner);
    claim.insert(
        "$expr",
        doc! { "$and": [live, { "$eq": ["$owner", { "$literal": owner }] }] },
    );
    claim
}

// formal: core — Match an operation only while its claim is unchanged. | BSON document | Null stands for a field that is still absent, and exact_filter refuses a list that holds the value. | agent_lifecycle_operations::rules::snapshot_guard
pub fn claim_snapshot(record: OperationFields<'_>) -> Document {
    let guard = snapshot_guard(record.status, record.claim, record.lease_token);
    exact_filter(doc! {
        "status": guard.status,
        "op_lease": guard.claim.cloned().map_or(Bson::Null, Bson::Document),
        "lease_token": guard.token.map_or(Bson::Null, Bson::from),
    })
}

/// Seal the outer claim in the transaction which admits fresh child work. The
/// operation may change hands while the new child is being planned. `claim`
/// matches the operation only while the token of the caller holds it.
// formal: core — Seal only the operation of this owner whose claim still lives. | MongoDB driver | One update under the live claim in the caller's transaction. | agent_lifecycle_operations::rules::claim_sealed
pub async fn seal_claim(
    operations: &Collection<Document>,
    claim: Document,
    owner: &str,
    session: &mut ClientSession,
) -> mongodb::error::Result<bool> {
    let sealed = operations
        .update_one(
            owned_claim(claim, owner),
            doc! { "$inc": { "creation_publication_fence": 1_i64 } },
        )
        .session(session)
        .await?;
    Ok(claim_sealed(sealed.matched_count))
}

// Expression type checks require a scalar date. Query $type/null predicates
// traverse arrays, which must not turn a malformed lease into authority.
// formal: core — Match a date that is due or was never set. | BSON document | Write the proved test for the named field. | agent_lifecycle_operations::rules::due_test
pub fn due_or_unset(field: &str) -> Document {
    let test = due_test();
    let path = format!("${field}");
    doc! { "$or": [
        { "$in": [{ "$type": &path }, [test.unset.0, test.unset.1]] },
        { "$and": [
            { "$eq": [{ "$type": &path }, test.time] },
            { (test.compare): [&path, test.clock] },
        ] },
    ] }
}

/// Early takeover is reserved for incarnation-owned claims. Prior
/// versions' claims remain eligible through their stored expiry.
// formal: core — Match the operations of one scan. | BSON document | Write one term alone, and two as alternatives. | agent_lifecycle_operations::rules::scope_terms
fn scope_filter(scope: ClaimScope) -> Document {
    let (first, other) = scope_terms(scope);
    match other {
        None => scope_term(first),
        Some(other) => doc! { "$or": [scope_term(first), scope_term(other)] },
    }
}

// formal: blocked — Write one term of a scan. | BSON document | The status must be one of the names itself, not a list that holds one. The time is compared by due_or_unset. | lifecycle_claims::each_scan_claims_its_own_operations
fn scope_term(term: ScopeTerm) -> Document {
    let names = match term.status {
        StatusTest::Is(status) => vec![status],
        StatusTest::OneOf(one, other) => vec![one, other],
    };
    doc! { "status": { "$in": &names }, "$expr": { "$and": [
        { "$in": ["$status", names] },
        due_or_unset(term.due),
    ] } }
}

// formal: core — Search the claims of members that are not known as live, in the shards of this worker. | BSON document | The filter only narrows the search: found_claim judges every row that comes back. | agent_lifecycle_operations::rules::lost_claim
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

/// The claim in this row, when it is one that the search asked for.
// formal: core — Judge the fields of a found row before its claim is named. | BSON getters and lists of the worker | A claim without a readable holder is refused by takeover. Also decided by agent_lifecycle_operations::rules::takeover_claim. | agent_lifecycle_operations::rules::lost_claim
fn found_claim(
    record: OperationFields<'_>,
    asked: LostClaims<'_>,
) -> Result<LifecycleTakeover, StoreError> {
    let claim = record.claim;
    let found = FoundClaim {
        schema_version: record.schema_version,
        status: record.status,
        member_bound: claim.is_some_and(|claim| claim.get_bool("member_bound").unwrap_or(false)),
        holder: claim.and_then(|claim| claim.get_str("holder").ok()),
        shard: record.shard_id,
    };
    if !lost_claim(
        &found,
        asked.live_members,
        asked.buckets,
        asked.include_unsharded,
    ) {
        return Err(invalid_claim());
    }
    takeover(record)
}

// formal: core — Match the exact claim that was read. | BSON document | Write every field of the proved guard. | agent_lifecycle_operations::rules::takeover_guard
fn takeover_filter(previous: &LifecycleTakeover) -> Option<Document> {
    let guard = takeover_guard(ReadClaim {
        status: &previous.status,
        shard: previous.shard_id,
        holder: &previous.holder,
        fence: previous.fence,
        token: &previous.token,
    })?;
    Some(exact_filter(doc! {
        "status": guard.claim.status,
        "shard_id": guard.claim.shard.map(i32::from),
        "op_lease.member_bound": guard.member_bound,
        "op_lease.holder": guard.claim.holder,
        "op_lease.op_fence": guard.claim.fence,
        "lease_token": guard.claim.token,
    }))
}

// formal: core — Give the operation to the new holder and count its fence. | BSON aggregation update | The holder is a literal and every other value comes from the server. The second stage writes the token from the fence of the first one. Also decided by agent_lifecycle_operations::rules::fence_source. | agent_lifecycle_operations::rules::claim_step
fn claim_update(member: &str, source: FenceSource) -> Vec<Document> {
    let step = claim_step(source);
    let stored = |counter: &str| doc! { "$ifNull": [counter, step.missing] };
    let prior = match step.prior {
        PriorFence::Exact(fence) => Bson::Int64(fence),
        // Retained documents may lack a fence. Preserve their attempts as the
        // lower bound when importing them into the fenced claim protocol.
        PriorFence::LargerOf(one, other) => {
            Bson::Document(doc! { "$max": [stored(one), stored(other)] })
        }
    };
    vec![
        doc! { "$set": {
            "attempts": { "$add": [stored(step.attempts), step.attempts_by] },
            "op_lease": {
                "holder": { "$literal": member },
                "member_bound": true,
                "op_fence": { "$add": [prior, step.fence_by] },
            },
        } },
        doc! { "$set": {
            "status": step.status,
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

    // formal: core — Search operations and members only while a holder is left. | MongoDB driver | Read the holders, then the members among them that have ended, then their operations. A row that is no lost claim, or does not name itself, is skipped with a warning. Also decided by agent_lifecycle_operations::rules::lost_claim and agent_lifecycle_operations::rules::takeover_claim. | agent_lifecycle_operations::rules::holders_left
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
            match found_claim((self.fields)(&record), asked) {
                Ok(candidate) => candidates.push(candidate),
                Err(error) => tracing::warn!(target: TARGET, %error,
                    "Ignoring malformed lifecycle takeover claim"),
            }
        }
        Ok(candidates)
    }

    /// Compare all of the terminated incarnation's custody even if its
    /// fallback lease is still live.
    // formal: core — Take the claim over only for another member and with a fence that can still be counted. | MongoDB driver and metrics | Read the ended member at the majority first. An unconfirmed end changes nothing. Also decided by agent_lifecycle_operations::rules::takeover_guard and agent_lifecycle_operations::rules::takeover_outcome. | agent_lifecycle_operations::rules::takeover_allowed
    pub async fn take_over(
        &self,
        previous: &LifecycleTakeover,
        successor: &str,
    ) -> Result<Option<R>, OperationError> {
        if !takeover_allowed(&previous.holder, successor, previous.fence) {
            return Err(invalid_claim().into());
        }
        let filter = takeover_filter(previous).ok_or_else(invalid_claim)?;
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
        filter.insert(
            "document_schema_version",
            doc! {
                "$eq": DOCUMENT_SCHEMA_VERSION,
                "$type": ["int", "long"],
                "$not": { "$type": "array" },
            },
        );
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
