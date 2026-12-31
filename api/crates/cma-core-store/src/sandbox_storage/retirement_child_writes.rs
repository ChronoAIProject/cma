//! Child writes that a Sandbox retirement fences: creation, new cleanup work and the settlement of a retired Agent.
use cma_kit_mongo::{signed, transactions::is_duplicate_key};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use layer2_core::SandboxId;
use mongodb::{
    bson::{doc, Document},
    error::Error,
    ClientSession, Collection,
};

use crate::guarded::{side_write_on_terminal, GuardedWriteError};
use crate::sandbox_transactions::{retirement_attempts::retryable_body_error, ApplyError};
use crate::transaction_terminal::publication::{commit_transaction, start_transaction};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::CoreStore;

pub mod rules;
use rules::{
    adds_item, child_insert_attempt, child_insert_step, child_settlement_plan,
    child_settlement_result, ChildInsertEnd, ChildInsertStep,
};

/// The final status, the retained lease and the update of one Agent settlement.
pub(super) struct ChildSettlement {
    status: &'static str,
    lease: Document,
    pub(super) update: Document,
}

impl CoreStore {
    /// Low-level child creation follows the same parent fence as public admissions.
    // formal: core — Repeat a lost insertion a bounded number of times, and end in Conflict after the last one. | MongoDB driver | An attempt that ends is returned as it is. A session that cannot start is unavailable. | sandbox_storage::retirement_child_writes::rules::child_insert_attempt
    pub async fn insert_retirement_child(
        &self,
        collection: &Collection<Document>,
        parent: &SandboxId,
        row: Document,
        work_query: fn(Document) -> Document,
    ) -> Result<(), SandboxStoreError> {
        let mut attempt = 0;
        while child_insert_attempt(attempt) {
            let step = self
                .insert_child_once(collection, parent, &row, work_query)
                .await?;
            match step {
                ChildInsertStep::Finished(result) => return result,
                ChildInsertStep::Unavailable(error) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()))
                }
                ChildInsertStep::Again => attempt += 1,
            }
        }
        Err(SandboxStoreError::Conflict)
    }

    // formal: core — Fence the parent, insert the child in the same transaction and judge how it ended. | MongoDB driver | The commit of a failed body is never sent. An error of the abort call is ignored, as before. | sandbox_storage::retirement_child_writes::rules::child_insert_step
    async fn insert_child_once(
        &self,
        collection: &Collection<Document>,
        parent: &SandboxId,
        row: &Document,
        work_query: fn(Document) -> Document,
    ) -> Result<ChildInsertStep<SandboxStoreError, Error>, SandboxStoreError> {
        let mut session = self
            .sandboxes()
            .client()
            .start_session()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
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
        let end = match inserted {
            Ok(true) => ChildInsertEnd::Sent(commit_transaction(&mut session).await),
            Ok(false) => {
                let _ = session.abort_guarded().await;
                ChildInsertEnd::Fenced
            }
            Err(error) => {
                let _ = session.abort_guarded().await;
                ChildInsertEnd::Failed {
                    retryable: retryable_body_error(&error),
                    duplicate: is_duplicate_key(&error),
                    error,
                }
            }
        };
        Ok(child_insert_step(
            end,
            SandboxStoreError::Conflict,
            SandboxStoreError::Duplicate,
        ))
    }

    /// Keep the raw retirement lease available to the command cutoff and retain
    /// its fence for future readers after the Agent's operation has settled.
    // formal: core — Write the settlement under the final status, revision and lease, and judge the guarded write. | MongoDB driver | One update matches all three. A settlement that cannot be built is corrupt and writes nothing. | sandbox_storage::retirement_child_writes::rules::child_settlement_result
    pub async fn settle_retired_agent(
        &self,
        session: &mut ClientSession,
        agent: &Agent,
        lease: &Document,
        fence: u64,
    ) -> Result<(), ApplyError> {
        let corrupt = |detail| ApplyError::Domain(SandboxStoreError::Corrupt(detail));
        let settlement = child_settlement(lease, fence, agent.revision).map_err(corrupt)?;
        let outcome = side_write_on_terminal(
            &self.agents(),
            session,
            agent.id.as_str(),
            settlement.status,
            agent.revision,
            &settlement.lease,
            settlement.update,
        )
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
            GuardedWriteError::Invalid(detail) => corrupt(detail),
        });
        child_settlement_result(outcome, ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

// formal: core — Set the fence of the raw lease, and record its operation with that fence and the Agent's revision. | cma-kit-mongo and BSON | The kit refuses a number beyond a signed integer. A lease without an operation is refused. | sandbox_storage::retirement_child_writes::rules::child_settlement_plan
pub(super) fn child_settlement(
    lease: &Document,
    fence: u64,
    revision: u64,
) -> Result<ChildSettlement, String> {
    let fence = signed(fence, "Agent retirement fence")?;
    let revision = signed(revision, "Agent retirement revision")?;
    let plan = child_settlement_plan(fence, revision);
    let mut lease = lease.clone();
    lease.insert(plan.lease_fence.0, plan.lease_fence.1);
    let operation = lease
        .get_str(plan.lease_operation)
        .map_err(|error| error.to_string())?;
    let settled = doc! {
        plan.operation: operation,
        (plan.fence.0): plan.fence.1,
        (plan.generation.0): plan.generation.1,
    };
    let (set, field) = plan.update;
    Ok(ChildSettlement {
        status: plan.status,
        update: doc! { set: { field: settled } },
        lease,
    })
}

/// Whether a save adds cleanup work that the stored Agent does not have.
// formal: core — Compare every next debt with all stored ones. | layer2-core equality | The domain type decides when two debts are equal. | sandbox_storage::retirement_child_writes::rules::adds_item
pub fn adds_obligation(previous: &Agent, next: &Agent) -> bool {
    adds_item(
        &previous.work.cleanup_debt,
        &next.work.cleanup_debt,
        |stored, debt| stored == debt,
    )
}
