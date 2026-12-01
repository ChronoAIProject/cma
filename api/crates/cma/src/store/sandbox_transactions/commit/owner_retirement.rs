use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::native_retirement_action::retryable_body_error;
use crate::store::sandbox_mongo::{
    commit_transaction, record_bson, start_transaction, CommitOutcome, MongoSandboxStore,
    TRANSACTION_ATTEMPTS,
};
use crate::store::sandbox_transactions::{
    atomic_retire::{seal_in_transaction, Seal},
    ApplyError,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer2_core::DeterministicKeyTree;
use mongodb::bson::{doc, DateTime};
use mongodb::options::ReadConcern;

pub(super) async fn retire(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    requested_at: &str,
) -> Result<Sandbox, SandboxStoreError> {
    let now_ms = DateTime::parse_rfc3339_str(requested_at)
        .map_err(|_| SandboxStoreError::InvalidTransaction("invalid retirement timestamp"))?
        .timestamp_millis();
    let member =
        store
            .agent_manager_instance
            .as_deref()
            .ok_or(SandboxStoreError::InvalidTransaction(
                "owner retirement has no manager identity",
            ))?;
    let op_id = DeterministicKeyTree::ingress_scope_key(
        sandbox.owner.as_str(),
        "retire_sandbox",
        sandbox.id.as_str(),
    );
    let outcome = seal(
        store,
        &RetireRequest {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: &op_id,
            member,
            now_ms,
        },
    )
    .await?;
    if matches!(
        outcome,
        RetirementOutcome::Sealed(_) | RetirementOutcome::Replayed(_)
    ) {
        store.sandbox_admitted.notify_one();
    }
    let receipt = record_bson(outcome.receipt()).map_err(SandboxStoreError::Corrupt)?;
    let row = store
        .sandboxes
        .find_one(doc! {
            "_id": sandbox.id.as_str(),
            "owner": sandbox.owner.as_str(),
            "status": { "$in": ["retiring", "retired"] },
            "owner_slot_released": true,
            "retirement_seal.receipt": receipt,
        })
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .ok_or(SandboxStoreError::Conflict)?;
    Seal::read_snapshot(&row).map(|(parent, _, _)| parent)
}

// Keep the concrete seal future available to the transaction store's Send API.
async fn seal(
    store: &MongoSandboxStore,
    request: &RetireRequest<'_>,
) -> Result<RetirementOutcome, SandboxStoreError> {
    let mut session = store.client.start_session().await.map_err(unavailable)?;
    for attempt in 0..TRANSACTION_ATTEMPTS {
        crate::store::contention::backoff(attempt).await;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let outcome = match seal_in_transaction(store, &mut session, request).await {
            Ok(outcome) => outcome,
            Err(error) => {
                let aborted = session.abort_guarded().await;
                match error {
                    ApplyError::Domain(error) => return Err(error),
                    ApplyError::Driver(error)
                        if retryable_body_error(&error) && attempt + 1 < TRANSACTION_ATTEMPTS =>
                    {
                        aborted.map_err(unavailable)?;
                        continue;
                    }
                    ApplyError::Driver(error) => return Err(unavailable(error)),
                }
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => return Ok(outcome),
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(error) => {
                return store
                    .confirm_retirement_seal(outcome, None)
                    .await?
                    .ok_or_else(|| unavailable(error));
            }
            CommitOutcome::Failed(error) => return Err(unavailable(error)),
        }
    }
    Err(SandboxStoreError::Unavailable(
        "retirement commit could not be confirmed".into(),
    ))
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
