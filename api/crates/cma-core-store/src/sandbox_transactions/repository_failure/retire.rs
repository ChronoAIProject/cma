//! Retire the Sandbox of a failed repository preparation with its operation.

use super::rules::{
    initial_preparation_failed, retirement_is_exclusive, row_is_held, FailedPreparation,
};
use super::{
    find, is_new_seal, is_original_task, is_same_allocation, prepared_source, sandbox_operation,
    RepositoryFailureCalls, TaskOperation,
};
use crate::agent_log_segments::transaction_scope::TransactionScope;
use crate::sandbox_transactions::retirement_seal::{RetireRequest, RetirementOutcome};
use crate::sandbox_transactions::{conflict, ApplyError};
use crate::work_lease_renewal::rules::renewal_expiry_millis;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};
use layer2_core::sandbox::store::RepositoryPreparationRuntime;
use layer2_core::sandbox::{Sandbox, Workspace};
use mongodb::bson::{doc, Bson, DateTime, Document};
use mongodb::ClientSession;
use serde::de::DeserializeOwned;

/// A Workspace whose preparation has failed in this transaction.
#[derive(Clone, Copy)]
pub struct RepositoryFailure<'a> {
    pub before: &'a Workspace,
    pub failed: &'a Workspace,
    pub runtime: &'a RepositoryPreparationRuntime,
    pub at: &'a str,
}

/// The Sandbox that may retire, and the operation that fails with it.
pub struct PreparedRepositoryRetirement<O> {
    sandbox: Sandbox,
    operation: O,
    agent_id: Option<String>,
    now_ms: i64,
    retire_id: String,
    failure: String,
}

impl CoreStore {
    /// Retire the Sandbox when the first preparation of its only Workspace has
    /// failed, and fail the operation in the same transaction.
    // formal: blocked — Prepare the retirement, seal the Sandbox, then fail the operation. | MongoDB driver | Decided by sandbox_transactions::repository_failure::rules::seal_is_new. | repository_failure::a_later_failure_reads_nothing
    pub async fn settle_repository_failure<S, O>(
        &self,
        store: &S,
        scope: &mut TransactionScope<'_>,
        failure: RepositoryFailure<'_>,
        calls: &RepositoryFailureCalls<S, O>,
    ) -> Result<Option<RetirementOutcome>, ApplyError>
    where
        O: DeserializeOwned + Send + Sync,
    {
        let session = scope.session();
        let Some(prepared) = self
            .prepare_repository_retirement(session, failure, calls)
            .await?
        else {
            return Ok(None);
        };
        let request = RetireRequest {
            sandbox_id: &prepared.sandbox.id,
            owner: &prepared.sandbox.owner,
            op_id: &prepared.retire_id,
            member: (calls.member)(store).unwrap_or("repository-failure"),
            now_ms: prepared.now_ms,
        };
        let outcome = (calls.seal)(store, scope, &request).await?;
        if !is_new_seal(&outcome) {
            return Err(conflict());
        }
        self.finish_repository_retirement(scope.session(), prepared, calls)
            .await?;
        Ok(Some(outcome))
    }

    // formal: blocked — Read the Sandbox, its operation and every other row that may hold work, then fence the Agent. | MongoDB driver and Layer 2 Workspace aggregate | Decided by sandbox_transactions::repository_failure::rules::retirement_is_exclusive. Each answer is read only after the one before it allowed the retirement. Every reason to keep the Sandbox ends without a write. | repository_failure::a_later_failure_reads_nothing
    async fn prepare_repository_retirement<S, O>(
        &self,
        session: &mut ClientSession,
        RepositoryFailure {
            before,
            failed,
            runtime,
            at,
        }: RepositoryFailure<'_>,
        calls: &RepositoryFailureCalls<S, O>,
    ) -> Result<Option<PreparedRepositoryRetirement<O>>, ApplyError>
    where
        O: DeserializeOwned + Send + Sync,
    {
        let Some(failure) = initial_failure(before, failed) else {
            return Ok(None);
        };
        let parent = doc! {"_id": before.sandbox_id.as_str()};
        let Some(parent) = find(&self.sandboxes(), parent, session).await? else {
            return Ok(None);
        };
        let sandbox = (calls.read_sandbox)(&parent).map_err(ApplyError::Domain)?;
        let Some(operation_id) = sandbox_operation(&sandbox) else {
            return Ok(None);
        };
        if !is_same_allocation(&sandbox, before, runtime) {
            tracing::debug!("Repository failure cleanup skipped: allocation authority changed");
            return Ok(None);
        }

        let Some(operation) = self
            .lifecycle_rows::<O>()
            .find_one(task_filter(operation_id, &sandbox))
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        else {
            return Ok(None);
        };
        let task = (calls.operation)(&operation);
        let original_task = is_original_task(task, before);
        let original_sandbox = if original_task {
            Some(self.is_original_sandbox(&sandbox, task, session).await?)
        } else {
            None
        };
        let other_authority = if original_sandbox == Some(true) {
            Some(self.has_other_authority(before, session).await?)
        } else {
            None
        };
        if !retirement_is_exclusive(original_task, original_sandbox, other_authority) {
            tracing::debug!(
                "Repository failure cleanup skipped: original operation lacks exclusive custody"
            );
            return Ok(None);
        }
        let Some(agent_id) = self
            .fence_starting_hierarchy(before, task, calls.read_agent, session)
            .await?
        else {
            tracing::debug!(
                "Repository failure cleanup skipped: Agent or worktree may have other work"
            );
            return Ok(None);
        };

        let now_ms =
            renewal_expiry_millis(layer2_core::seconds_from_rfc3339(at)).ok_or_else(conflict)?;
        let retire_id = format!("repository-retire:{operation_id}");

        Ok(Some(PreparedRepositoryRetirement {
            sandbox,
            operation,
            agent_id,
            now_ms,
            retire_id,
            failure,
        }))
    }

    // formal: blocked — Fail the operation as it was read. | MongoDB driver | Decided by sandbox_transactions::repository_failure::rules::row_is_held. | repository_failure::a_task_fails_only_as_it_was_read
    async fn finish_repository_retirement<S, O>(
        &self,
        session: &mut ClientSession,
        prepared: PreparedRepositoryRetirement<O>,
        calls: &RepositoryFailureCalls<S, O>,
    ) -> Result<(), ApplyError>
    where
        O: Send + Sync,
    {
        let task = (calls.operation)(&prepared.operation);
        let claim = (calls.claim)(&prepared.operation);
        // The operation and the teardown obligation commit together. A restart
        // cannot lose the original error or resume provisioning this operation.
        let changed = self
            .lifecycle_rows::<O>()
            .update_one(
                claimed_task_filter(claim, task, prepared.sandbox.owner.as_str()),
                doc! { "$set": {
                    "status": "failed", "phase": "failed", "error": prepared.failure,
                    "sandbox_id": prepared.sandbox.id.as_str(), "agent_id": prepared.agent_id,
                    "connection": Bson::Null, "lease_token": Bson::Null, "lease_expires_at": Bson::Null,
                    "updated_at": DateTime::now(),
                }, "$unset": { "op_lease.holder": "", "op_lease.member_bound": "" } },
            )
            .session(session)
            .await
            .map_err(ApplyError::Driver)?;
        if !row_is_held(changed.matched_count) {
            return Err(conflict());
        }
        Ok(())
    }
}

/// The error text of a failed first preparation. Every other failure keeps the
/// Sandbox.
// formal: blocked — Borrow the named fields of the Workspace before and after its failure. | Layer 2 Workspace aggregate | Decided by sandbox_transactions::repository_failure::rules::initial_preparation_failed. | repository_failure::only_a_first_repository_failure_ends_the_sandbox
pub fn initial_failure(before: &Workspace, failed: &Workspace) -> Option<String> {
    let reason = failed.failed.as_ref()?;
    initial_preparation_failed(FailedPreparation {
        class: &reason.class,
        before: before.status,
        is_initial: before.is_initial_preparation(),
        was_ready: before.ready_at.is_some(),
        profile_slot: before.bootstrap_profile_slot(),
        source: prepared_source(&before.source),
        after: failed.status,
    })
    .then(|| format!("{}: {}", reason.class, reason.detail))
}

/// The unfinished operation that created this Sandbox.
// formal: blocked — Name the stored operation, its owner and its open states. | BSON | No choice here. The filter holds the comparison. | repository_failure::a_task_fails_only_as_it_was_read
pub fn task_filter(operation_id: &str, sandbox: &Sandbox) -> Document {
    doc! {
        "_id": operation_id,
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "owner": sandbox.owner.as_str(),
        "$or": [{"sandbox_id": sandbox.id.as_str()}, {"sandbox_id": Bson::Null}],
        "status": {"$in": ["queued", "running", "waiting_for_connection"]},
    }
}

/// The operation with the claim and the Sandbox that were read.
// formal: blocked — Name the claim, the owner and the recorded Sandbox. | BSON | No choice here. The filter holds the comparison. | repository_failure::a_task_fails_only_as_it_was_read
pub fn claimed_task_filter(claim: Document, task: TaskOperation<'_>, owner: &str) -> Document {
    doc! { "$and": [
        claim,
        { "_id": task.id, "owner": owner,
          "sandbox_id": task.sandbox_id,
          "document_schema_version": DOCUMENT_SCHEMA_VERSION },
    ] }
}
