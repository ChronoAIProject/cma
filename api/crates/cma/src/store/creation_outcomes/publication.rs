use super::*;
use cma_am_mongo_primitives::guarded::{
    check_fence, FenceCheck, GuardedWriteError, TransitionOutcome,
};
use layer1_public::rest::AgentLifecycleFailure;
use layer2_core::sandbox::{store::SandboxAdmission, SandboxOrigin};
use sha2::{Digest, Sha256};

const LIFECYCLES: &str = super::super::agent_lifecycle_operations::COLLECTION;

enum ClaimGuard {
    Current(u64),
    Denied(TransitionOutcome),
}

fn claim_fence(token: &str) -> Option<u64> {
    let (_, epoch) = token.strip_prefix("claim:")?.split_once(':')?;
    epoch.parse().ok()
}

fn live_claim(id: &str, token: &str) -> Document {
    doc! { "_id": id, "status": "running", "lease_token": token,
    "document_schema_version": schema::DOCUMENT_SCHEMA_VERSION,
    "$expr": { "$and": [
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

pub(in crate::store) async fn write_claimed_outcome(
    operations: &Collection<Document>,
    client: &mongodb::Client,
    id: &str,
    token: &str,
    update: Document,
) -> Result<bool, StoreError> {
    let mut session = client.start_session().await.map_err(driver)?;
    transaction::start_transaction(&mut session)
        .await
        .map_err(driver)?;
    let attempt =
        transition_claimed_outcome(operations, &mut session, id, token, doc! {}, update).await;
    match attempt {
        Ok(TransitionOutcome::Applied) => match transaction::commit_transaction(&mut session).await
        {
            transaction::CommitOutcome::Committed => Ok(true),
            transaction::CommitOutcome::Retry(error)
            | transaction::CommitOutcome::Failed(error)
            | transaction::CommitOutcome::Unknown(error) => Err(driver(error)),
        },
        result => {
            session.abort_guarded().await.map_err(driver)?;
            result.map(|_| false).map_err(lifecycle_write_error)
        }
    }
}

pub(in crate::store) async fn transition_claimed_outcome(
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
    cma_am_mongo_primitives::guarded_update!(operations, session, id, fence, "running", update,)
        .await
}

fn lifecycle_write_error(error: GuardedWriteError) -> StoreError {
    match error {
        GuardedWriteError::Invalid(error) => StoreError::Malformed(error),
        GuardedWriteError::Mongo(error) => driver(error),
    }
}

pub(in crate::store) fn failure_update(
    id: &str,
    error: &str,
    failure: Option<AgentLifecycleFailure>,
) -> Result<Document, StoreError> {
    let receipt =
        TerminalReceipt::from_outcome(id, None, Some(error), failure.as_ref())?.into_bson()?;
    let mut fields = doc! { "status": "failed", "phase": "failed", "error": error,
    "lease_token": Bson::Null, "lease_expires_at": Bson::Null, "updated_at": DateTime::now(),
    "terminal_receipt": receipt };
    if let Some(failure) = failure {
        fields.insert(
            "failure",
            mongodb::bson::serialize_to_bson(&failure)
                .map_err(|error| StoreError::Malformed(error.to_string()))?,
        );
    }
    Ok(doc! {"$set": fields})
}

pub(super) fn operation_id_sha256(id: &str) -> String {
    format!("{:x}", Sha256::digest(id.as_bytes()))
}

fn pending(owner: &str, fence: &CreationFence) -> Document {
    doc! {"_id": &fence.record_id, "document_schema_version": VERSION, "owner": owner,
    "generation": &fence.generation, "epoch": &fence.epoch, "state.kind": "pending"}
}

fn live_direct(mut filter: Document) -> Document {
    filter.insert("operation_id", doc! {"$exists": false});
    filter.insert("$expr", doc! {"$gt": ["$lease_until", "$$NOW"]});
    filter
}

pub(in crate::store) async fn link_operation(
    database: &Database,
    owner: &str,
    fence: &CreationFence,
    id: &str,
    session: &mut ClientSession,
) -> Result<bool, mongodb::error::Error> {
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

pub(in crate::store) async fn publish_sandbox(
    database: &Database,
    admission: &SandboxAdmission,
    sandbox_id: &str,
    session: &mut ClientSession,
) -> Result<bool, mongodb::error::Error> {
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
            let operations = database.collection::<Document>(LIFECYCLES);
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

fn refusal(code: RefusalCode) -> Document {
    let code = code.code();
    doc! {"$set":{"state":{"kind":"refused","code":code}}}
}

pub(super) async fn refuse_validation(
    records: &Collection<Document>,
    owner: &SubjectId,
    fence: &CreationFence,
    session: &mut ClientSession,
) -> Result<bool, mongodb::error::Error> {
    let mut filter = live_direct(pending(owner.as_str(), fence));
    filter.insert("operation", "agent_bootstrap");
    records
        .update_one(filter, refusal(RefusalCode::CreationFailed))
        .session(session)
        .await
        .map(|result| result.matched_count == 1)
}

pub(super) async fn refuse_direct(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    code: RefusalCode,
) -> Result<bool, mongodb::error::Error> {
    let filter = live_direct(pending(owner.as_str(), fence));
    let settled = majority_collection::<Document>(database, COLLECTION)
        .update_one(filter, refusal(code))
        .await?
        .matched_count
        == 1;
    if settled {
        tracing::info!(creation_proof = %fence.record_id, reason = code.code(), "Sandbox creation refusal committed");
    }
    Ok(settled)
}

pub(in crate::store) async fn refuse_with_operation(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    id: &str,
    lease: &str,
    operation_failure: Document,
    code: RefusalCode,
) -> Result<bool, StoreError> {
    settle_operation(
        database,
        owner,
        fence,
        id,
        live_operation(owner.as_str(), id, lease),
        operation_failure,
        code,
    )
    .await
}

pub(in crate::store) async fn cancel_with_operation(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    id: &str,
    operation_failure: Document,
) -> Result<bool, StoreError> {
    let filter = doc! {"_id":id, "owner":owner.as_str(), "document_schema_version":schema::DOCUMENT_SCHEMA_VERSION,
    "status":{"$in":["queued","running","waiting_for_connection"]}};
    settle_operation(
        database,
        owner,
        fence,
        id,
        filter,
        operation_failure,
        RefusalCode::CreationCancelled,
    )
    .await
}

pub(super) async fn recover_failed_operation(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    id: &str,
) -> Result<bool, StoreError> {
    let filter = doc! {"_id":id, "owner":owner.as_str(), "document_schema_version":schema::DOCUMENT_SCHEMA_VERSION,
    "status":"failed", "lease_token":Bson::Null, "lease_expires_at":Bson::Null};
    settle_operation(
        database,
        owner,
        fence,
        id,
        filter,
        doc! {"$inc":{"creation_publication_fence":1_i64}},
        RefusalCode::CreationFailed,
    )
    .await
}

pub(in crate::store) async fn cancellation_committed(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    id: &str,
) -> Result<bool, StoreError> {
    let mut filter = pending(owner.as_str(), fence);
    filter.insert("operation_id", id);
    filter.insert("operation", "agent_bootstrap");
    filter.insert("state.kind", "refused");
    filter.insert("state.code", RefusalCode::CreationCancelled.code());
    majority_collection::<Document>(database, COLLECTION)
        .find_one(filter)
        .projection(doc! {"_id":1})
        .max_time(IO_BUDGET)
        .await
        .map(|row| row.is_some())
        .map_err(driver)
}

async fn settle_operation(
    database: &Database,
    owner: &SubjectId,
    fence: &CreationFence,
    id: &str,
    mut operation_filter: Document,
    operation_failure: Document,
    code: RefusalCode,
) -> Result<bool, StoreError> {
    operation_filter.insert("sandbox_id", Bson::Null);
    operation_filter.insert("agent_id", Bson::Null);
    operation_filter.insert("creation_fence.record_id", &fence.record_id);
    operation_filter.insert("creation_fence.generation", &fence.generation);
    operation_filter.insert("creation_fence.epoch", &fence.epoch);
    for _ in 0..4 {
        let mut session = database.client().start_session().await.map_err(driver)?;
        transaction::start_transaction(&mut session)
            .await
            .map_err(driver)?;
        let attempt = async {
            let operations = database.collection::<Document>(LIFECYCLES);
            if !settle_lifecycle(
                &operations,
                &mut session,
                id,
                &operation_filter,
                &operation_failure,
            )
            .await?
            {
                return Ok(false);
            }
            let mut filter = pending(owner.as_str(), fence);
            filter.insert("operation_id", id);
            filter.insert("operation", "agent_bootstrap");
            let result = database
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
                session.abort_guarded().await.map_err(driver)?;
                return Ok(false);
            }
            Err(GuardedWriteError::Mongo(error)) if transaction::is_transient(&error) => {
                session.abort_guarded().await.map_err(driver)?;
                continue;
            }
            Err(error) => {
                session.abort_guarded().await.map_err(driver)?;
                return Err(lifecycle_write_error(error));
            }
        }
        match transaction::commit_transaction(&mut session).await {
            transaction::CommitOutcome::Committed => {
                tracing::info!(creation_proof = %fence.record_id, operation_id_sha256 = %operation_id_sha256(id), reason = code.code(), "Sandbox lifecycle creation refusal committed");
                return Ok(true);
            }
            transaction::CommitOutcome::Retry(_) => continue,
            transaction::CommitOutcome::Unknown(error) => {
                tracing::warn!(creation_proof = %fence.record_id, operation_id_sha256 = %operation_id_sha256(id), reason = code.code(), "Sandbox lifecycle creation refusal commit acknowledgement unavailable");
                return Err(driver(error));
            }
            transaction::CommitOutcome::Failed(error) => return Err(driver(error)),
        }
    }
    Err(StoreError::Unavailable(
        "Sandbox creation refusal retry budget exhausted".into(),
    ))
}

fn guarded_driver(error: GuardedWriteError) -> mongodb::error::Error {
    match error {
        GuardedWriteError::Mongo(error) => error,
        GuardedWriteError::Invalid(error) => mongodb::error::Error::custom(error),
    }
}

async fn settle_lifecycle(
    operations: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    filter: &Document,
    update: &Document,
) -> Result<bool, GuardedWriteError> {
    if let Ok(token) = filter.get_str("lease_token") {
        return transition_claimed_outcome(
            operations,
            session,
            id,
            token,
            filter.clone(),
            update.clone(),
        )
        .await
        .map(|outcome| outcome == TransitionOutcome::Applied);
    }
    let Some(row) = operations
        .find_one(filter.clone())
        .projection(doc! { "status": 1, "op_lease.op_fence": 1 })
        .session(&mut *session)
        .await?
    else {
        return Ok(false);
    };
    if let Some(lease) = row.get("op_lease").filter(|lease| *lease != &Bson::Null) {
        let invalid = |field| GuardedWriteError::Invalid(format!("invalid lifecycle {field}"));
        let lease = lease.as_document().ok_or_else(|| invalid("lease"))?;
        let fence = lease
            .get_i64("op_fence")
            .or_else(|_| lease.get_i32("op_fence").map(i64::from))
            .ok()
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| invalid("fence"))?;
        let status = row.get_str("status").map_err(|_| invalid("status"))?;
        if check_fence(operations, session, id, fence).await? != FenceCheck::Current {
            return Ok(false);
        }
        let result = cma_am_mongo_primitives::guarded_update!(
            operations,
            session,
            id,
            fence,
            status,
            update.clone(),
        )
        .await?;
        return Ok(result == TransitionOutcome::Applied);
    }
    // Recovery must also settle historical unclaimed rows. Their exact proof
    // linkage and status stay in the transaction's compare-and-set.
    let sealed = operations
        .update_one(filter.clone(), update.clone())
        .session(session)
        .await?;
    Ok(sealed.matched_count == 1)
}

#[cfg(test)]
pub(in crate::store) async fn routes(
    store: &CreationOutcomes,
) -> (
    axum::Router,
    std::sync::Arc<super::super::MongoAgentLifecycleStore>,
    tokio::sync::OwnedSemaphorePermit,
) {
    let mut operations = super::super::MongoAgentLifecycleStore::open(&store.database)
        .await
        .unwrap();
    operations.creation_writer_epoch = Some(store.config.epoch.clone());
    operations.creation_terminal_settlement_enabled = store.config.terminal_settlement;
    let operations = std::sync::Arc::new(operations);
    let (routes, slots) =
        crate::agent_lifecycle::creation_test_router(&store.database, operations.clone()).await;
    let backend: std::sync::Arc<dyn Backend> = std::sync::Arc::new(store.clone());
    (routes.layer(axum::Extension(backend)), operations, slots)
}
