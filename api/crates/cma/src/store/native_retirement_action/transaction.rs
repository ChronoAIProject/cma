use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::store::outbox_debts::Origin;
use crate::store::sandbox_mongo::is_duplicate_key;
use crate::store::sandbox_transactions::atomic_retire::{
    publish_in_transaction, seal_in_transaction,
};
use crate::store::sandbox_transactions::ApplyError;
use cma_am_mongo_primitives::guarded::{preempt_with_fence, GuardedWriteError, PreemptionOutcome};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::{SandboxEventKind, WorkspaceStatus, WorkspaceWorkStep};
use layer2_core::WorkspaceId;
use mongodb::bson::Bson;
use mongodb::Collection;

pub(super) fn child_error(error: impl std::fmt::Display) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string()))
}

pub(super) async fn close_hierarchy(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    origin: &Origin,
    at: &str,
    now_ms: i64,
    member: &str,
) -> Result<(), ApplyError> {
    let lease = ActiveOpLease::successor(
        None,
        origin.op_id.clone(),
        MajorOpKind::RetireSandbox,
        member.into(),
        now_ms,
    )
    .ok_or_else(|| child_error("invalid retirement child lease"))?;
    let lease = mongodb::bson::serialize_to_document(&lease).map_err(child_error)?;
    super::capture::close_agents(store, tx, origin, at, &lease).await?;
    for (collection, is_workspace) in [(&store.worktrees, false), (&store.workspaces, true)] {
        let mut rows = collection
            .find(doc! { "sandbox_id": origin.sandbox_id.as_str(), "status": { "$ne": "removed" } })
            .session(&mut *tx)
            .await
            .map_err(ApplyError::Driver)?;
        while let Some(row) = rows
            .next(&mut *tx)
            .await
            .transpose()
            .map_err(ApplyError::Driver)?
        {
            let id = row.get_str("_id").map_err(child_error)?;
            let update = child_status_fields(&row, origin, "removed")?;
            let fields = if is_workspace {
                let mut workspace =
                    crate::store::workspaces::read_workspace(&row).map_err(ApplyError::Domain)?;
                workspace.revision =
                    u64::try_from(update.get_i64("revision").map_err(child_error)?)
                        .map_err(child_error)?;
                workspace.status = WorkspaceStatus::Removed;
                workspace.removed_at = Some(at.into());
                workspace.failed = None;
                workspace.work.schedule(WorkspaceWorkStep::None, at.into());
                crate::store::workspaces::workspace_replacement_fields(&workspace)
                    .map_err(ApplyError::Domain)?
            } else {
                update
            };
            preempt_child(collection, tx, id, &lease, doc! { "$set": fields }).await?;
            if is_workspace {
                crate::store::sandbox_events::append_in_transaction(
                    store,
                    tx,
                    &origin.sandbox_id,
                    at.into(),
                    SandboxEventKind::WorkspaceRemoved {
                        workspace_id: WorkspaceId(id.into()),
                    },
                )
                .await?;
            }
        }
    }
    Ok(())
}

pub(super) fn child_status_fields(
    row: &Document,
    origin: &Origin,
    status: &str,
) -> Result<Document, ApplyError> {
    let record = row.get_document("record").map_err(child_error)?;
    if row.get_str("owner").ok() != Some(origin.owner_id.as_str())
        || record.get_str("owner").ok() != Some(origin.owner_id.as_str())
        || record.get_str("sandbox_id").ok() != Some(origin.sandbox_id.as_str())
        || row.get("_id") != record.get("id")
        || row.get("status") != record.get("status")
        || row.get("revision") != record.get("revision")
    {
        return Err(child_error("retirement child lineage disagrees"));
    }
    let revision = row
        .get_i64("revision")
        .map_err(child_error)?
        .checked_add(1)
        .ok_or_else(|| child_error("retirement child revision overflow"))?;
    Ok(doc! {
        "status": status,
        "record.status": status,
        "revision": revision,
        "record.revision": revision,
    })
}

pub(super) async fn preempt_child(
    collection: &Collection<Document>,
    tx: &mut ClientSession,
    id: &str,
    lease: &Document,
    mutation: Document,
) -> Result<u64, ApplyError> {
    match preempt_with_fence(collection, tx, id, lease.clone(), mutation)
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
            GuardedWriteError::Invalid(error) => child_error(error),
        })? {
        PreemptionOutcome::Applied { fence } => Ok(fence),
        _ => Err(ApplyError::Domain(SandboxStoreError::Conflict)),
    }
}

impl MongoSandboxStore {
    #[cfg(test)]
    pub(crate) async fn seal_retirement(
        &self,
        request: &RetireRequest<'_>,
    ) -> Result<RetirementOutcome, SandboxStoreError> {
        self.seal_retirement_with_wake(request, |_, _| {}).await
    }

    pub(crate) async fn seal_retirement_with_wake(
        &self,
        request: &RetireRequest<'_>,
        wake: impl FnOnce(&SandboxId, &RetirementOutcome),
    ) -> Result<RetirementOutcome, SandboxStoreError> {
        let outcome = self
            .retirement_transaction(async |tx| seal_in_transaction(self, tx, request).await)
            .await?;
        if matches!(
            outcome,
            RetirementOutcome::Sealed(_) | RetirementOutcome::Replayed(_)
        ) {
            wake(request.sandbox_id, &outcome);
        }
        Ok(outcome)
    }

    pub(crate) async fn publish_retirement(
        &self,
        target: &RetireTarget<'_>,
        now_ms: i64,
        retention: std::time::Duration,
    ) -> Result<RetirementPublication, SandboxStoreError> {
        self.retirement_transaction(async |tx| {
            publish_in_transaction(self, tx, target, now_ms, retention).await
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn check_retirement_removal(
        &self,
        target: &crate::sandbox::native_retire::RetireTarget<'_>,
        now: Option<&str>,
    ) -> Result<bool, SandboxStoreError> {
        self.retirement_transaction(async |tx| {
            crate::store::sandbox_transactions::atomic_retire::retirement_allows_removal(
                self, tx, target, now,
            )
            .await
        })
        .await
    }

    pub(in crate::store) async fn retirement_transaction<T>(
        &self,
        apply: impl AsyncFn(&mut ClientSession) -> Result<T, ApplyError>,
    ) -> Result<T, SandboxStoreError> {
        let mut tx = self.client.start_session().await.map_err(unavailable)?;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            start_transaction(&mut tx).await.map_err(unavailable)?;
            let result = match apply(&mut tx).await {
                Ok(result) => result,
                Err(error) => {
                    tx.abort_guarded().await.map_err(unavailable)?;
                    match error {
                        ApplyError::Driver(error)
                            if is_transient(&error) || is_duplicate_key(&error) =>
                        {
                            continue
                        }
                        ApplyError::Driver(error) => return Err(unavailable(error)),
                        ApplyError::Domain(error) => return Err(error),
                    }
                }
            };
            match commit_transaction(&mut tx).await {
                CommitOutcome::Committed => return Ok(result),
                // A fresh snapshot checks the persisted seal and exact fence
                // before doing any work after an ambiguous result.
                CommitOutcome::Retry(_) | CommitOutcome::Unknown(_) => continue,
                CommitOutcome::Failed(error) => return Err(unavailable(error)),
            }
        }
        Err(SandboxStoreError::Unavailable(
            "retirement commit could not be confirmed".into(),
        ))
    }
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
