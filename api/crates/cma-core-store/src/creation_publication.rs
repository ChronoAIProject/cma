//! Publication of a creation result together with its lifecycle operation.

use std::time::Duration;

use cma_kit_mongo::transactions::is_transient;
use layer2_core::sandbox::store::{CreationFence, SandboxAdmission};
use layer2_core::{sandbox::SandboxOrigin, StoreError, SubjectId};
use mongodb::{
    bson::{doc, Bson, Document},
    error::Error,
    ClientSession, Collection, Database,
};
use sha2::{Digest, Sha256};

use crate::creation_expiry::rules::expired_creation_settled;
use crate::creation_settlement;
use crate::creation_startup::{records, COLLECTION};
use crate::guarded::{check_fence, GuardedWriteError, TransitionOutcome};
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::DOCUMENT_SCHEMA_VERSION;

pub mod rules;
use rules::{
    claim_proceeds, claim_split, commits_outcome, confirmed_commit, creation_route,
    creation_settlement_step, live_claim_plan, settlement_attempt, token_fence, ClaimSeen,
    CreationRoute, PublishedOrigin, SettlementEnd, SettlementStep,
};

const IO_BUDGET: Duration = Duration::from_millis(750);

/// One creation and the lifecycle operation that publishes its result.
#[derive(Clone, Copy)]
pub struct LinkedCreation<'a> {
    pub database: &'a Database,
    /// The collection of the lifecycle operations.
    pub operations: &'a str,
    pub owner: &'a SubjectId,
    pub fence: &'a CreationFence,
    pub id: &'a str,
}

/// The fence of a live claim, or why the claim may not write.
type ClaimGuard = Result<u64, TransitionOutcome>;

// formal: core — Split a lease token into its holder and the number behind the last colon. | Rust text slices and integer parser | The rule gives the place of that colon. It is an ASCII character, so both slices are whole text. | creation_publication::rules::claim_split
fn claim_parts(token: &str) -> Option<(&str, Option<i64>)> {
    let split = claim_split(token.as_bytes())?;
    Some((&token[6..split], token[split + 1..].parse().ok()))
}

// formal: core — Name the holder and the fence of a lease token. | Rust text slices and integer parser | A text that is no signed integer names no fence. | creation_publication::rules::token_fence
pub fn claim_identity(token: &str) -> Option<(&str, i64)> {
    let (holder, fence) = claim_parts(token)?;
    let fence = token_fence(holder, fence)?;
    Some((holder, fence))
}

// formal: blocked — Give the fence of a lease token as an unsigned number. | Rust integer conversion | The fence is above zero, so the conversion always succeeds. No choice here. | creation_publication::a_claim_token_names_its_holder_and_a_positive_fence
pub fn claim_fence(token: &str) -> Option<u64> {
    let (_, fence) = claim_identity(token)?;
    u64::try_from(fence).ok()
}

// formal: core — Match one running operation only while this token holds its lease. | BSON Document | The database clock decides about the expiry. A token without a claim matches no row. | creation_publication::rules::live_claim_plan
pub fn live_claim(id: &str, token: &str) -> Document {
    let Some(claim) = live_claim_plan(claim_identity(token)) else {
        return doc! { "_id": id, "$expr": false };
    };
    doc! { "_id": id, "status": claim.status, "lease_token": token,
    "op_lease.holder": claim.holder, "op_lease.op_fence": claim.fence,
    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
    "$expr": { "$and": [
        // Numeric equality alone would also match a double or an array element.
        { "$in": [{ "$type": "$op_lease.op_fence" }, [claim.fence_types.0, claim.fence_types.1]] },
        { "$eq": [{ "$type": "$lease_expires_at" }, claim.expiry_type] },
        { "$gt": ["$lease_expires_at", claim.clock] },
    ] } }
}

// formal: core — Check the claim of the token and seal its operation in the same transaction. | MongoDB driver | The write under the holder predicate keeps expiry and a concurrent takeover from authorizing a later write. | creation_publication::rules::claim_proceeds
async fn guard_claim(
    operations: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    token: &str,
    filter: Document,
) -> Result<ClaimGuard, GuardedWriteError> {
    let named = claim_fence(token);
    let fence = match claim_proceeds(named, ClaimSeen::Token) {
        Ok(fence) => fence,
        Err(denied) => return Ok(Err(denied)),
    };
    let check = check_fence(operations, session, id, fence).await?;
    if let Err(denied) = claim_proceeds(named, ClaimSeen::Fence(check)) {
        return Ok(Err(denied));
    }
    let sealed = operations
        .update_one(
            doc! { "$and": [filter, doc! { "op_lease.op_fence": fence as i64 }] },
            doc! { "$inc": { "creation_publication_fence": 1_i64 } },
        )
        .session(session)
        .await?;
    Ok(claim_proceeds(named, ClaimSeen::Seal(sealed.matched_count)))
}

// formal: blocked — Write a running operation under the guarded claim of its token. | MongoDB driver and the shared guarded write | A denied claim returns its own outcome and writes nothing. No choice here. | creation_publication::a_denied_claim_writes_nothing
pub async fn transition_claimed_outcome(
    operations: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    token: &str,
    predicate: Document,
    update: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let filter = doc! { "$and": [live_claim(id, token), predicate] };
    match guard_claim(operations, session, id, token, filter).await? {
        Ok(fence) => {
            crate::guarded_update!(operations, session, id, fence, "running", update).await
        }
        Err(denied) => Ok(denied),
    }
}

// formal: core — Commit the outcome of a claimed operation only after it was written. | MongoDB driver | Any other outcome aborts. An abort that fails is reported before that outcome. | creation_publication::rules::commits_outcome
pub async fn write_claimed_outcome(
    operations: &Collection<Document>,
    client: &mongodb::Client,
    id: &str,
    token: &str,
    update: Document,
) -> Result<bool, StoreError> {
    let mut session = client.start_session().await.map_err(evidence_unavailable)?;
    start_transaction(&mut session)
        .await
        .map_err(evidence_unavailable)?;
    let written =
        transition_claimed_outcome(operations, &mut session, id, token, doc! {}, update).await;
    match written {
        Ok(outcome) if commits_outcome(outcome) => {
            confirmed_outcome(commit_transaction(&mut session).await)
        }
        denied => {
            session
                .abort_guarded()
                .await
                .map_err(evidence_unavailable)?;
            denied.map(|_| false).map_err(lifecycle_write_error)
        }
    }
}

// formal: core — Report the outcome as stored only after a confirmed commit. | MongoDB driver error | Every other commit result is unavailable. | creation_publication::rules::confirmed_commit
fn confirmed_outcome(resolution: CommitOutcome) -> Result<bool, StoreError> {
    confirmed_commit(resolution).map_err(evidence_unavailable)?;
    Ok(true)
}

// formal: core — Tell the shared settlement whether the claimed operation was written. | MongoDB driver and the shared guarded write | A driver failure keeps its error. | creation_publication::rules::commits_outcome
async fn settles_claimed(
    operations: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    token: &str,
    predicate: Document,
    update: Document,
) -> Result<bool, GuardedWriteError> {
    let outcome =
        transition_claimed_outcome(operations, session, id, token, predicate, update).await?;
    Ok(commits_outcome(outcome))
}

// formal: blocked — Name a failed operation write in the words of the store contract. | Layer 2 store errors | One word for each error. | creation_publication::errors_keep_their_kind_and_text
#[doc(hidden)]
pub fn lifecycle_write_error(error: GuardedWriteError) -> StoreError {
    match error {
        GuardedWriteError::Invalid(error) => StoreError::Malformed(error),
        GuardedWriteError::Mongo(error) => evidence_unavailable(error),
    }
}

// formal: blocked — Give a guarded write error as a driver error. | MongoDB driver error | The driver's own error is kept, and a text becomes a custom error. | creation_publication::errors_keep_their_kind_and_text
#[doc(hidden)]
pub fn guarded_driver(error: GuardedWriteError) -> Error {
    match error {
        GuardedWriteError::Mongo(error) => error,
        GuardedWriteError::Invalid(error) => Error::custom(error),
    }
}

/// The text of every driver failure at this evidence store.
// formal: blocked — Give one text for every driver failure. | Rust text | The driver's own text is not reported. | creation_publication::errors_keep_their_kind_and_text
pub fn evidence_unavailable(_: Error) -> StoreError {
    StoreError::Unavailable("Sandbox creation evidence store is unavailable".into())
}

// formal: blocked — Hash an operation id for the log. | SHA-256 | No choice here. | creation_publication::errors_keep_their_kind_and_text
pub fn operation_id_sha256(id: &str) -> String {
    format!("{:x}", Sha256::digest(id.as_bytes()))
}

// formal: blocked — Match the pending proof of this owner and fence. | BSON Document | Fixed fields. No choice here. | creation_publication::a_direct_proof_settles_only_while_it_is_live
fn pending(owner: &str, fence: &CreationFence) -> Document {
    doc! {"_id": &fence.record_id, "document_schema_version": DOCUMENT_SCHEMA_VERSION, "owner": owner,
    "generation": &fence.generation, "epoch": &fence.epoch, "state.kind": "pending"}
}

// formal: blocked — Match a proof only without an operation and before its lease ends. | BSON Document | The database clock decides about the end. No choice here. | creation_publication::a_direct_proof_settles_only_while_it_is_live
fn live_direct(mut filter: Document) -> Document {
    filter.insert("operation_id", doc! {"$exists": false});
    filter.insert("$expr", doc! {"$gt": ["$lease_until", "$$NOW"]});
    filter
}

// formal: blocked — Match the live claim of one owner. | BSON Document | No choice here. | creation_publication::a_sandbox_is_published_on_the_path_of_its_origin
fn live_operation(owner: &str, id: &str, token: &str) -> Document {
    let mut filter = live_claim(id, token);
    filter.insert("owner", owner);
    filter
}

// formal: blocked — Write a refusal with the code of the caller. | BSON Document | No choice here. | creation_publication::a_direct_proof_settles_only_while_it_is_live
fn refusal(code: &str) -> Document {
    doc! {"$set":{"state":{"kind":"refused","code":code}}}
}

// formal: core — Write one proof on the session of its operation. | MongoDB driver | The filter holds the identity and the state of the proof. | creation_expiry::rules::expired_creation_settled
async fn write_proof(
    proofs: &Collection<Document>,
    filter: Document,
    update: Document,
    session: &mut ClientSession,
) -> Result<bool, Error> {
    let written = proofs.update_one(filter, update).session(session).await?;
    Ok(expired_creation_settled(written.matched_count))
}

// formal: blocked — Link a live direct proof to its lifecycle operation. | MongoDB driver | One fixed filter and update. No choice here. | creation_publication::a_direct_proof_settles_only_while_it_is_live
pub async fn link_operation(
    database: &Database,
    owner: &str,
    fence: &CreationFence,
    id: &str,
    session: &mut ClientSession,
) -> Result<bool, Error> {
    let mut filter = live_direct(pending(owner, fence));
    filter.insert("operation", "agent_bootstrap");
    let proofs = database.collection::<Document>(COLLECTION);
    write_proof(&proofs, filter, doc! {"$set":{"operation_id":id}}, session).await
}

// formal: blocked — Name the origin of a Sandbox for the rule. | Layer 2 Sandbox origin | One word for each origin. | creation_publication::a_sandbox_is_published_on_the_path_of_its_origin
fn published_origin(origin: &SandboxOrigin) -> PublishedOrigin<'_> {
    match origin {
        SandboxOrigin::Manual => PublishedOrigin::Manual,
        SandboxOrigin::Lifecycle { operation_id } => PublishedOrigin::Lifecycle(operation_id),
        SandboxOrigin::Trigger { .. } => PublishedOrigin::Other,
    }
}

// formal: core — Publish the created Sandbox on its own proof, directly or under the claim of its operation. | MongoDB driver | A denied claim and a proof that no longer waits publish nothing. | creation_publication::rules::creation_route
pub async fn publish_sandbox(
    database: &Database,
    operations: &str,
    admission: &SandboxAdmission,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> Result<bool, Error> {
    let fence = admission.creation_fence.as_ref();
    let lease = fence.and_then(|fence| fence.lifecycle_lease.as_ref());
    let lease = lease.map(|(id, token)| (id.as_str(), token.as_str()));
    let origin = published_origin(&admission.sandbox.origin);
    let owner = admission.sandbox.owner.as_str();
    let filter = match creation_route(fence, origin, lease) {
        CreationRoute::Nothing => return Ok(true),
        CreationRoute::Refused => return Ok(false),
        CreationRoute::Direct(fence) => {
            let mut filter = live_direct(pending(owner, fence));
            filter.insert("operation", "sandbox");
            filter
        }
        CreationRoute::Linked { fence, id, token } => {
            let operations = database.collection::<Document>(operations);
            let live = live_operation(owner, id, token);
            let claim = guard_claim(&operations, session, id, token, live).await;
            if claim.map_err(guarded_driver)?.is_err() {
                return Ok(false);
            }
            let mut filter = pending(owner, fence);
            filter.insert("operation_id", id);
            filter.insert("operation", "agent_bootstrap");
            filter
        }
    };
    let proofs = database.collection::<Document>(COLLECTION);
    let created = doc! {"$set":{"state":{"kind":"created","sandbox_id":sandbox_id}}};
    write_proof(&proofs, filter, created, session).await
}

// formal: blocked — Refuse a live direct proof of a lifecycle request. | MongoDB driver | One fixed filter and update. No choice here. | creation_publication::a_direct_proof_settles_only_while_it_is_live
pub async fn refuse_validation(
    proofs: &Collection<Document>,
    owner: &SubjectId,
    fence: &CreationFence,
    code: &str,
    session: &mut ClientSession,
) -> Result<bool, Error> {
    let mut filter = live_direct(pending(owner.as_str(), fence));
    filter.insert("operation", "agent_bootstrap");
    write_proof(proofs, filter, refusal(code), session).await
}

// formal: core — Refuse a live direct proof with one majority write. | MongoDB driver and tracing | A refusal that settled the proof is logged. | creation_expiry::rules::expired_creation_settled
pub async fn refuse_direct(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    code: &'static str,
) -> Result<bool, Error> {
    let filter = live_direct(pending(owner.as_str(), fence));
    let written = records(database).update_one(filter, refusal(code)).await?;
    let settled = expired_creation_settled(written.matched_count);
    if settled {
        tracing::info!(creation_proof = %fence.record_id, reason = code, "Sandbox creation refusal committed");
    }
    Ok(settled)
}

impl LinkedCreation<'_> {
    // formal: blocked — Refuse the creation under the live claim of its operation. | MongoDB driver | One fixed filter. No choice here. | creation_publication::a_settlement_writes_the_operation_and_its_proof
    pub async fn refuse(
        self,
        lease: &str,
        operation_failure: Document,
        code: &'static str,
    ) -> Result<bool, StoreError> {
        let filter = live_operation(self.owner.as_str(), self.id, lease);
        self.settle(filter, operation_failure, code).await
    }

    // formal: blocked — Refuse the creation of an operation that has not ended. | MongoDB driver | One fixed filter with three statuses. No choice here. | creation_publication::a_settlement_writes_the_operation_and_its_proof
    pub async fn cancel(
        self,
        operation_failure: Document,
        code: &'static str,
    ) -> Result<bool, StoreError> {
        let filter = doc! {"_id":self.id, "owner":self.owner.as_str(), "document_schema_version":DOCUMENT_SCHEMA_VERSION,
        "status":{"$in":["queued","running","waiting_for_connection"]}};
        self.settle(filter, operation_failure, code).await
    }

    // formal: blocked — Refuse the creation of an operation that failed without publishing it. | MongoDB driver | One fixed filter and update. No choice here. | creation_publication::a_settlement_writes_the_operation_and_its_proof
    pub async fn recover_failed(self, code: &'static str) -> Result<bool, StoreError> {
        let filter = doc! {"_id":self.id, "owner":self.owner.as_str(), "document_schema_version":DOCUMENT_SCHEMA_VERSION,
        "status":"failed", "lease_token":Bson::Null, "lease_expires_at":Bson::Null};
        let sealed = doc! {"$inc":{"creation_publication_fence":1_i64}};
        self.settle(filter, sealed, code).await
    }

    // formal: blocked — Tell whether the creation is refused with this code. | MongoDB driver | One majority read with a fixed filter. No choice here. | creation_publication::a_settlement_writes_the_operation_and_its_proof
    pub async fn is_refused(self, code: &str) -> Result<bool, StoreError> {
        let mut filter = pending(self.owner.as_str(), self.fence);
        filter.insert("operation_id", self.id);
        filter.insert("operation", "agent_bootstrap");
        filter.insert("state.kind", "refused");
        filter.insert("state.code", code);
        records(self.database)
            .find_one(filter)
            .projection(doc! {"_id":1})
            .max_time(IO_BUDGET)
            .await
            .map(|row| row.is_some())
            .map_err(evidence_unavailable)
    }

    // formal: core — Repeat a lost settlement a bounded number of times and report how the last one ended. | MongoDB driver and tracing | Only an operation that published nothing is settled. The log names the operation by its hash. | creation_publication::rules::settlement_attempt
    async fn settle(
        self,
        mut operation_filter: Document,
        operation_failure: Document,
        code: &'static str,
    ) -> Result<bool, StoreError> {
        operation_filter.insert("sandbox_id", Bson::Null);
        operation_filter.insert("agent_id", Bson::Null);
        operation_filter.insert("creation_fence.record_id", &self.fence.record_id);
        operation_filter.insert("creation_fence.generation", &self.fence.generation);
        operation_filter.insert("creation_fence.epoch", &self.fence.epoch);
        let mut attempt = 0;
        while settlement_attempt(attempt) {
            match self
                .settle_once(&operation_filter, &operation_failure, code)
                .await?
            {
                SettlementStep::Again => attempt += 1,
                SettlementStep::NotSettled => return Ok(false),
                SettlementStep::Settled => {
                    tracing::info!(creation_proof = %self.fence.record_id, operation_id_sha256 = %operation_id_sha256(self.id), reason = code, "Sandbox lifecycle creation refusal committed");
                    return Ok(true);
                }
                SettlementStep::Refused(error) => return Err(lifecycle_write_error(error)),
                SettlementStep::Unavailable(error) => return Err(evidence_unavailable(error)),
                SettlementStep::Unacknowledged(error) => {
                    tracing::warn!(creation_proof = %self.fence.record_id, operation_id_sha256 = %operation_id_sha256(self.id), reason = code, "Sandbox lifecycle creation refusal commit acknowledgement unavailable");
                    return Err(evidence_unavailable(error));
                }
            }
        }
        Err(StoreError::Unavailable(
            "Sandbox creation refusal retry budget exhausted".into(),
        ))
    }

    // formal: core — Settle the operation and its proof in one transaction and judge how it ended. | MongoDB driver | Only a settlement of both is committed. An abort that fails is reported before the end of the attempt. | creation_publication::rules::creation_settlement_step
    async fn settle_once(
        self,
        operation_filter: &Document,
        operation_failure: &Document,
        code: &str,
    ) -> Result<SettlementStep<GuardedWriteError, Error>, StoreError> {
        let client = self.database.client();
        let mut session = client.start_session().await.map_err(evidence_unavailable)?;
        start_transaction(&mut session)
            .await
            .map_err(evidence_unavailable)?;
        let end = match self
            .settle_both(operation_filter, operation_failure, code, &mut session)
            .await
        {
            Ok(true) => {
                let sent = commit_transaction(&mut session).await;
                return Ok(creation_settlement_step(SettlementEnd::Sent(sent)));
            }
            Ok(false) => SettlementEnd::NotSettled,
            Err(error) => SettlementEnd::Failed {
                transient: transient_label(&error),
                error,
            },
        };
        session
            .abort_guarded()
            .await
            .map_err(evidence_unavailable)?;
        Ok(creation_settlement_step(end))
    }

    // formal: blocked — Settle the operation first, and then the proof that is linked to it. | MongoDB driver | An operation that is not settled leaves the proof alone. The parts have their own rules. | creation_publication::a_settlement_writes_the_operation_and_its_proof
    async fn settle_both(
        self,
        operation_filter: &Document,
        operation_failure: &Document,
        code: &str,
        session: &mut ClientSession,
    ) -> Result<bool, GuardedWriteError> {
        let operations = self.database.collection::<Document>(self.operations);
        let settled = creation_settlement::settle_lifecycle(
            &operations,
            session,
            self.id,
            operation_filter,
            operation_failure,
            settles_claimed,
            claim_identity,
            |message| GuardedWriteError::Invalid(message.into()),
        )
        .await?;
        if !settled {
            return Ok(false);
        }
        let mut filter = pending(self.owner.as_str(), self.fence);
        filter.insert("operation_id", self.id);
        filter.insert("operation", "agent_bootstrap");
        let proofs = self.database.collection::<Document>(COLLECTION);
        Ok(write_proof(&proofs, filter, refusal(code), session).await?)
    }
}

// formal: blocked — Read the driver's label of a failed write. | MongoDB driver error | A text error has no label. The rule decides what that means. | creation_publication::errors_keep_their_kind_and_text
#[doc(hidden)]
pub fn transient_label(error: &GuardedWriteError) -> Option<bool> {
    match error {
        GuardedWriteError::Invalid(_) => None,
        GuardedWriteError::Mongo(error) => Some(is_transient(error)),
    }
}
