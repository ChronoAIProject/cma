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

use crate::creation_settlement;
use crate::creation_startup::{records, COLLECTION};
use crate::guarded::{check_fence, FenceCheck, GuardedWriteError, TransitionOutcome};
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::DOCUMENT_SCHEMA_VERSION;

const IO_BUDGET: Duration = Duration::from_millis(750);

async fn settle_lifecycle(
    operations: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    filter: &Document,
    update: &Document,
) -> Result<bool, GuardedWriteError> {
    creation_settlement::settle_lifecycle(
        operations,
        session,
        id,
        filter,
        update,
        async |operations, session, id, token, predicate, update| {
            transition_claimed_outcome(operations, session, id, token, predicate, update)
                .await
                .map(|outcome| outcome == TransitionOutcome::Applied)
        },
        claim_identity,
        |message| GuardedWriteError::Invalid(message.into()),
    )
    .await
}

enum ClaimGuard {
    Current(u64),
    Denied(TransitionOutcome),
}

pub fn claim_fence(token: &str) -> Option<u64> {
    let (_, fence) = claim_identity(token)?;
    u64::try_from(fence).ok()
}

pub fn claim_identity(token: &str) -> Option<(&str, i64)> {
    let (holder, fence) = token.strip_prefix("claim:")?.rsplit_once(':')?;
    let fence = fence.parse::<i64>().ok()?;
    (!holder.is_empty() && fence > 0).then_some((holder, fence))
}

pub fn live_claim(id: &str, token: &str) -> Document {
    let Some((holder, fence)) = claim_identity(token) else {
        return doc! { "_id": id, "$expr": false };
    };
    doc! { "_id": id, "status": "running", "lease_token": token,
    "op_lease.holder": holder, "op_lease.op_fence": fence,
    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
    "$expr": { "$and": [
        // Numeric equality alone would also match a double or an array element.
        { "$in": [{ "$type": "$op_lease.op_fence" }, ["int", "long"]] },
        { "$eq": [{ "$type": "$lease_expires_at" }, "date"] },
        { "$gt": ["$lease_expires_at", "$$NOW"] },
    ] } }
}

async fn guard_claim(
    operations: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    token: &str,
    filter: Document,
) -> Result<ClaimGuard, GuardedWriteError> {
    let Some(fence) = claim_fence(token) else {
        return Ok(ClaimGuard::Denied(TransitionOutcome::Superseded));
    };
    match check_fence(operations, session, id, fence).await? {
        FenceCheck::Current => {}
        FenceCheck::StaleFence => return Ok(ClaimGuard::Denied(TransitionOutcome::StaleFence)),
        FenceCheck::Superseded => return Ok(ClaimGuard::Denied(TransitionOutcome::Superseded)),
    }
    // Acquire the write under the server-clock holder predicate so expiry and
    // concurrent takeover cannot authorize a write in the same transaction.
    let sealed = operations
        .update_one(
            doc! { "$and": [filter, doc! { "op_lease.op_fence": fence as i64 }] },
            doc! { "$inc": { "creation_publication_fence": 1_i64 } },
        )
        .session(session)
        .await?;
    Ok(if sealed.matched_count == 1 {
        ClaimGuard::Current(fence)
    } else {
        ClaimGuard::Denied(TransitionOutcome::Superseded)
    })
}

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
    let attempt =
        transition_claimed_outcome(operations, &mut session, id, token, doc! {}, update).await;
    match attempt {
        Ok(TransitionOutcome::Applied) => match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(true),
            CommitOutcome::Retry(error)
            | CommitOutcome::Failed(error)
            | CommitOutcome::Unknown(error) => Err(evidence_unavailable(error)),
        },
        result => {
            session
                .abort_guarded()
                .await
                .map_err(evidence_unavailable)?;
            result.map(|_| false).map_err(lifecycle_write_error)
        }
    }
}

pub async fn transition_claimed_outcome(
    operations: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    token: &str,
    predicate: Document,
    update: Document,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let filter = doc! { "$and": [live_claim(id, token), predicate] };
    let fence = match guard_claim(operations, session, id, token, filter).await? {
        ClaimGuard::Current(fence) => fence,
        ClaimGuard::Denied(outcome) => return Ok(outcome),
    };
    crate::guarded_update!(operations, session, id, fence, "running", update,).await
}

fn lifecycle_write_error(error: GuardedWriteError) -> StoreError {
    match error {
        GuardedWriteError::Invalid(error) => StoreError::Malformed(error),
        GuardedWriteError::Mongo(error) => evidence_unavailable(error),
    }
}

pub fn operation_id_sha256(id: &str) -> String {
    format!("{:x}", Sha256::digest(id.as_bytes()))
}

fn pending(owner: &str, fence: &CreationFence) -> Document {
    doc! {"_id": &fence.record_id, "document_schema_version": DOCUMENT_SCHEMA_VERSION, "owner": owner,
    "generation": &fence.generation, "epoch": &fence.epoch, "state.kind": "pending"}
}

fn live_direct(mut filter: Document) -> Document {
    filter.insert("operation_id", doc! {"$exists": false});
    filter.insert("$expr", doc! {"$gt": ["$lease_until", "$$NOW"]});
    filter
}

pub async fn link_operation(
    database: &Database,
    owner: &str,
    fence: &CreationFence,
    id: &str,
    session: &mut ClientSession,
) -> Result<bool, Error> {
    let mut filter = live_direct(pending(owner, fence));
    filter.insert("operation", "agent_bootstrap");
    database
        .collection::<Document>(COLLECTION)
        .update_one(filter, doc! {"$set":{"operation_id":id}})
        .session(session)
        .await
        .map(|result| result.matched_count == 1)
}

fn live_operation(owner: &str, id: &str, token: &str) -> Document {
    let mut filter = live_claim(id, token);
    filter.insert("owner", owner);
    filter
}

pub async fn publish_sandbox(
    database: &Database,
    operations: &str,
    admission: &SandboxAdmission,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> Result<bool, Error> {
    let Some(fence) = &admission.creation_fence else {
        return Ok(true);
    };
    let owner = admission.sandbox.owner.as_str();
    let mut filter = pending(owner, fence);
    match (&admission.sandbox.origin, &fence.lifecycle_lease) {
        (SandboxOrigin::Manual, None) => {
            filter = live_direct(filter);
            filter.insert("operation", "sandbox");
        }
        (SandboxOrigin::Lifecycle { operation_id }, Some((id, lease))) if operation_id == id => {
            let operations = database.collection::<Document>(operations);
            let claim = guard_claim(
                &operations,
                session,
                id,
                lease,
                live_operation(owner, id, lease),
            )
            .await
            .map_err(guarded_driver)?;
            if !matches!(claim, ClaimGuard::Current(_)) {
                return Ok(false);
            }
            filter.insert("operation_id", id);
            filter.insert("operation", "agent_bootstrap");
        }
        _ => return Ok(false),
    }
    database
        .collection::<Document>(COLLECTION)
        .update_one(
            filter,
            doc! {"$set":{"state":{"kind":"created","sandbox_id":sandbox_id}}},
        )
        .session(session)
        .await
        .map(|result| result.matched_count == 1)
}

fn refusal(code: &str) -> Document {
    doc! {"$set":{"state":{"kind":"refused","code":code}}}
}

pub async fn refuse_validation(
    records: &Collection<Document>,
    owner: &SubjectId,
    fence: &CreationFence,
    code: &str,
    session: &mut ClientSession,
) -> Result<bool, Error> {
    let mut filter = live_direct(pending(owner.as_str(), fence));
    filter.insert("operation", "agent_bootstrap");
    records
        .update_one(filter, refusal(code))
        .session(session)
        .await
        .map(|result| result.matched_count == 1)
}

pub async fn refuse_direct(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    code: &'static str,
) -> Result<bool, Error> {
    let filter = live_direct(pending(owner.as_str(), fence));
    let settled = records(database)
        .update_one(filter, refusal(code))
        .await?
        .matched_count
        == 1;
    if settled {
        tracing::info!(creation_proof = %fence.record_id, reason = code, "Sandbox creation refusal committed");
    }
    Ok(settled)
}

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

impl LinkedCreation<'_> {
    pub async fn refuse(
        self,
        lease: &str,
        operation_failure: Document,
        code: &'static str,
    ) -> Result<bool, StoreError> {
        let filter = live_operation(self.owner.as_str(), self.id, lease);
        self.settle(filter, operation_failure, code).await
    }

    pub async fn cancel(
        self,
        operation_failure: Document,
        code: &'static str,
    ) -> Result<bool, StoreError> {
        let filter = doc! {"_id":self.id, "owner":self.owner.as_str(), "document_schema_version":DOCUMENT_SCHEMA_VERSION,
        "status":{"$in":["queued","running","waiting_for_connection"]}};
        self.settle(filter, operation_failure, code).await
    }

    pub async fn recover_failed(self, code: &'static str) -> Result<bool, StoreError> {
        let filter = doc! {"_id":self.id, "owner":self.owner.as_str(), "document_schema_version":DOCUMENT_SCHEMA_VERSION,
        "status":"failed", "lease_token":Bson::Null, "lease_expires_at":Bson::Null};
        let sealed = doc! {"$inc":{"creation_publication_fence":1_i64}};
        self.settle(filter, sealed, code).await
    }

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
        for _ in 0..4 {
            let mut session = self
                .database
                .client()
                .start_session()
                .await
                .map_err(evidence_unavailable)?;
            start_transaction(&mut session)
                .await
                .map_err(evidence_unavailable)?;
            let attempt = async {
                let operations = self.database.collection::<Document>(self.operations);
                if !settle_lifecycle(
                    &operations,
                    &mut session,
                    self.id,
                    &operation_filter,
                    &operation_failure,
                )
                .await?
                {
                    return Ok(false);
                }
                let mut filter = pending(self.owner.as_str(), self.fence);
                filter.insert("operation_id", self.id);
                filter.insert("operation", "agent_bootstrap");
                let result = self
                    .database
                    .collection::<Document>(COLLECTION)
                    .update_one(filter, refusal(code))
                    .session(&mut session)
                    .await?;
                Ok::<_, GuardedWriteError>(result.matched_count == 1)
            }
            .await;
            match attempt {
                Ok(true) => {}
                Ok(false) => {
                    session
                        .abort_guarded()
                        .await
                        .map_err(evidence_unavailable)?;
                    return Ok(false);
                }
                Err(GuardedWriteError::Mongo(error)) if is_transient(&error) => {
                    session
                        .abort_guarded()
                        .await
                        .map_err(evidence_unavailable)?;
                    continue;
                }
                Err(error) => {
                    session
                        .abort_guarded()
                        .await
                        .map_err(evidence_unavailable)?;
                    return Err(lifecycle_write_error(error));
                }
            }
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => {
                    tracing::info!(creation_proof = %self.fence.record_id, operation_id_sha256 = %operation_id_sha256(self.id), reason = code, "Sandbox lifecycle creation refusal committed");
                    return Ok(true);
                }
                CommitOutcome::Retry(_) => continue,
                CommitOutcome::Unknown(error) => {
                    tracing::warn!(creation_proof = %self.fence.record_id, operation_id_sha256 = %operation_id_sha256(self.id), reason = code, "Sandbox lifecycle creation refusal commit acknowledgement unavailable");
                    return Err(evidence_unavailable(error));
                }
                CommitOutcome::Failed(error) => return Err(evidence_unavailable(error)),
            }
        }
        Err(StoreError::Unavailable(
            "Sandbox creation refusal retry budget exhausted".into(),
        ))
    }
}

fn guarded_driver(error: GuardedWriteError) -> Error {
    match error {
        GuardedWriteError::Mongo(error) => error,
        GuardedWriteError::Invalid(error) => Error::custom(error),
    }
}

/// The text of every driver failure at this evidence store.
pub fn evidence_unavailable(_: Error) -> StoreError {
    StoreError::Unavailable("Sandbox creation evidence store is unavailable".into())
}
