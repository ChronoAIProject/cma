use super::*;
use crate::store::sandbox_mongo::is_duplicate_key;
use cma_am_mongo_primitives::guarded::{
    side_write_on_terminal, GuardedWriteError, TransitionOutcome,
};

/// Low-level child creation follows the same parent fence as public admissions.
pub(in crate::store) async fn insert_child(
    store: &MongoSandboxStore,
    collection: &mongodb::Collection<Document>,
    parent: &SandboxId,
    row: Document,
) -> Result<(), SandboxStoreError> {
    for _ in 0..TRANSACTION_ATTEMPTS {
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let inserted = async {
            start_transaction(&mut session).await?;
            if !fence_obligation(store, parent, &mut session).await? {
                return Ok(false);
            }
            collection
                .insert_one(row.clone())
                .session(&mut session)
                .await?;
            Ok(true)
        }
        .await;
        match inserted {
            Ok(true) => {}
            Ok(false) => {
                let _ = session.abort_guarded().await;
                return Err(SandboxStoreError::Conflict);
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                if retryable_body_error(&error) {
                    continue;
                }
                if is_duplicate_key(&error) {
                    return Err(SandboxStoreError::Duplicate);
                }
                return Err(unavailable(error));
            }
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(()),
            CommitOutcome::Retry(_) => {}
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                return Err(unavailable(error))
            }
        }
    }
    Err(SandboxStoreError::Conflict)
}

/// Keep the raw retirement lease available to the command cutoff and retain
/// its fence for future readers after the Agent's operation has settled.
pub(in crate::store) async fn settle_retired_agent(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    agent: &Agent,
    lease: &Document,
    fence: u64,
) -> Result<(), ApplyError> {
    let stored_fence = signed(fence, "Agent retirement fence").map_err(transaction::child_error)?;
    let revision =
        signed(agent.revision, "Agent retirement revision").map_err(transaction::child_error)?;
    let mut lease = lease.clone();
    lease.insert("op_fence", stored_fence);
    let op_id = lease.get_str("op_id").map_err(transaction::child_error)?;
    let result = side_write_on_terminal(
        &store.agents,
        session,
        agent.id.as_str(),
        "deleted",
        agent.revision,
        &lease,
        doc! {"$set": {"agent_settled_operation": {
            "operation_id": op_id,
            "op_fence": stored_fence,
            "observation_generation": revision,
        }}},
    )
    .await
    .map_err(|error| match error {
        GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
        GuardedWriteError::Invalid(detail) => transaction::child_error(detail),
    })?;
    match result {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::StaleFence | TransitionOutcome::Superseded => {
            Err(ApplyError::Domain(SandboxStoreError::Conflict))
        }
    }
}

pub(in crate::store) fn adds_obligation(previous: &Agent, next: &Agent) -> bool {
    next.work
        .cleanup_debt
        .iter()
        .any(|debt| !previous.work.cleanup_debt.contains(debt))
}

/// Serialize publication of a new obligation with the deletion admission.
/// Both writers update the same parent in their own transactions. A snapshot
/// read alone would allow a writer that started before custody to publish.
pub(in crate::store) async fn fence_obligation(
    store: &MongoSandboxStore,
    sandbox: &SandboxId,
    session: &mut ClientSession,
) -> Result<bool, mongodb::error::Error> {
    let result = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(doc! {
                "_id": sandbox.as_str(),
                "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                FIELD: { "$exists": false },
                "retirement_seal": { "$exists": false },
                "status": { "$nin": ["retiring", "retired"] },
            }),
            doc! { "$inc": { CHILD_WRITE_FENCE: 1_i64 } },
        )
        .session(&mut *session)
        .await?;
    if result.matched_count == 1 {
        return Ok(true);
    }
    // The low-level Agent store also supports rows whose parent was already
    // absent. Only absence in this transaction permits that legacy operation.
    let parent = store
        .sandboxes
        .find_one(doc! { "_id": sandbox.as_str() })
        .projection(doc! { "_id": 1 })
        .session(session)
        .await?;
    Ok(parent.is_none())
}
