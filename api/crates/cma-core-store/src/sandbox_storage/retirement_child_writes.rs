//! Child writes that a Sandbox retirement fences: creation, new cleanup work and the settlement of a retired Agent.
use cma_kit_mongo::{signed, transactions::is_duplicate_key};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use layer2_core::SandboxId;
use mongodb::{
    bson::{doc, Document},
    error::Error,
    ClientSession, Collection,
};

use super::retirement_receipt::TRANSACTION_ATTEMPTS;
use crate::guarded::{side_write_on_terminal, GuardedWriteError, TransitionOutcome};
use crate::sandbox_transactions::{retirement_attempts::retryable_body_error, ApplyError};
use crate::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::CoreStore;

fn unavailable(error: Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

fn child_error(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

impl CoreStore {
    /// Low-level child creation follows the same parent fence as public admissions.
    pub async fn insert_retirement_child(
        &self,
        collection: &Collection<Document>,
        parent: &SandboxId,
        row: Document,
        work_query: fn(Document) -> Document,
    ) -> Result<(), SandboxStoreError> {
        for _ in 0..TRANSACTION_ATTEMPTS {
            let mut session = self
                .sandboxes()
                .client()
                .start_session()
                .await
                .map_err(unavailable)?;
            let inserted = async {
                start_transaction(&mut session).await?;
                if !self
                    .fence_retirement_obligation(parent.as_str(), &mut session, work_query)
                    .await?
                {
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
    pub async fn settle_retired_agent(
        &self,
        session: &mut ClientSession,
        agent: &Agent,
        lease: &Document,
        fence: u64,
    ) -> Result<(), ApplyError> {
        let stored_fence = signed(fence, "Agent retirement fence").map_err(child_error)?;
        let revision = signed(agent.revision, "Agent retirement revision").map_err(child_error)?;
        let mut lease = lease.clone();
        lease.insert("op_fence", stored_fence);
        let op_id = lease.get_str("op_id").map_err(child_error)?;
        let result = side_write_on_terminal(
            &self.agents(),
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
            GuardedWriteError::Invalid(detail) => child_error(detail),
        })?;
        match result {
            TransitionOutcome::Applied => Ok(()),
            TransitionOutcome::StaleFence | TransitionOutcome::Superseded => {
                Err(ApplyError::Domain(SandboxStoreError::Conflict))
            }
        }
    }
}

pub fn adds_obligation(previous: &Agent, next: &Agent) -> bool {
    next.work
        .cleanup_debt
        .iter()
        .any(|debt| !previous.work.cleanup_debt.contains(debt))
}
