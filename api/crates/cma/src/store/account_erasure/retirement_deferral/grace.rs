//! Scoped discovery and renewable custody for the numbered retirement grace sweep.
use futures_util::TryStreamExt as _;
use layer2_core::agent_ownership::{ScopedCursor, WorkScope};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError, MAX_PAGE_SIZE};
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer2_core::SandboxId;
use mongodb::bson::{doc, DateTime, Document};

use super::{purge_due, PurgeError, PurgeOutcome};
use crate::store::{
    sandbox_mongo::{
        commit_transaction, is_transient, start_transaction, CommitOutcome, MongoSandboxStore,
        TRANSACTION_ATTEMPTS,
    },
    sandbox_worker_store::purge_in_transaction,
    transaction_terminal::GuardedTerminal as _,
    work_schema::admitted::SealedRetirement,
};

impl MongoSandboxStore {
    pub(crate) async fn due_retired_purges(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
        now: &str,
    ) -> Result<Vec<SealedRetirement>, SandboxStoreError> {
        if limit == 0
            || limit > MAX_PAGE_SIZE
            || after.is_some_and(|cursor| !scope.accepts_cursor(cursor))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.buckets.is_empty() {
            return Ok(Vec::new());
        }
        let mut filter = doc! {
            "shard_id": {"$in": scope.buckets.iter().copied().map(i32::from).collect::<Vec<_>>()},
            "status": "retired",
            "op_lease.op_kind": "retire_sandbox",
            "retirement_seal.receipt": {"$type": "object"},
            "purge_after": {"$type": "string", "$lte": now},
            "work_ready_at": {"$lte": now},
            "$or": [
                {"work_lease_expires_at": mongodb::bson::Bson::Null},
                {"work_lease_expires_at": {"$lte": now}},
            ],
            "ledger_maintenance": {"$exists": false},
            (super::super::sandbox_claims::FIELD): {"$exists": false},
        };
        if let Some(cursor) = after {
            filter.insert("_id", doc! {"$gt": cursor.after.as_str()});
        }
        self.sandboxes
            .clone_with_type::<SealedRetirement>()
            .find(crate::store::work_schema::query(
                crate::store::sandbox_quarantine::exclude(filter),
            ))
            .projection(doc! {"_id": 1, "owner": 1, "shard_id": 1, "op_lease": 1})
            .sort(doc! {"_id": 1})
            .limit(i64::from(limit))
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
            .try_collect()
            .await
            .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))
    }

    pub(crate) async fn purge_sandbox_with_outcome(
        &self,
        id: &SandboxId,
        expected_revision: u64,
        now: &str,
    ) -> Result<PurgeOutcome, SandboxStoreError> {
        let sandbox = self
            .get_sandbox(id)
            .await?
            .ok_or(SandboxStoreError::NotFound)?;
        if sandbox.revision != expected_revision
            || sandbox.status != SandboxStatus::Retired
            || !sandbox.credential.revoke_debt.is_empty()
            || !purge_due(&sandbox, now)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut last_transient = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let mut session = self
                .client
                .start_session()
                .await
                .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
            if let Err(error) = start_transaction(&mut session).await {
                if is_transient(&error) {
                    last_transient = Some(error.to_string());
                    continue;
                }
                return Err(SandboxStoreError::Unavailable(error.to_string()));
            }
            let outcome =
                match purge_in_transaction(self, id, expected_revision, now, &mut session).await {
                    Ok(outcome) => outcome,
                    Err(PurgeError::Conflict) => {
                        let _ = session.abort_guarded().await;
                        return Err(SandboxStoreError::Conflict);
                    }
                    Err(PurgeError::Driver(error)) if is_transient(&error) => {
                        let _ = session.abort_guarded().await;
                        last_transient = Some(error.to_string());
                        continue;
                    }
                    Err(PurgeError::Driver(error)) => {
                        let _ = session.abort_guarded().await;
                        return Err(SandboxStoreError::Unavailable(error.to_string()));
                    }
                };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(outcome),
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    return if outcome == PurgeOutcome::Purged
                        && self.get_sandbox(id).await?.is_none()
                    {
                        Ok(PurgeOutcome::Purged)
                    } else {
                        Err(SandboxStoreError::Unavailable(format!(
                            "sandbox purge commit remained unknown: {error}"
                        )))
                    };
                }
                CommitOutcome::Failed(error) => {
                    return Err(SandboxStoreError::Unavailable(error.to_string()));
                }
            }
        }
        Err(SandboxStoreError::Unavailable(format!(
            "sandbox purge exhausted its retry budget: {}",
            last_transient.unwrap_or_else(|| "no driver result".into())
        )))
    }
}

pub(in crate::store) fn retired_purge_claim(
    sandbox: &Sandbox,
    retirement: &SealedRetirement,
    mut work: Document,
) -> Result<Option<Document>, SandboxStoreError> {
    let lease = &retirement.op_lease;
    if sandbox.status != SandboxStatus::Retired
        || sandbox.owner != retirement.owner
        || sandbox.operation_lease() != Some(lease)
        || lease.op_kind != MajorOpKind::RetireSandbox
    {
        return Ok(None);
    }
    let Some(purge_after) = sandbox.purge_after.as_deref() else {
        return Ok(None);
    };
    let deadline =
        DateTime::parse_rfc3339_str(purge_after).map_err(|_| SandboxStoreError::Conflict)?;
    work.remove("work_pending");
    Ok(Some(doc! {"$and": [work, {
        "status": "retired",
        "owner": retirement.owner.as_str(),
        "shard_id": i32::from(retirement.shard_id),
        "purge_after": purge_after,
        "op_lease": crate::store::sandbox_mongo::record_bson(lease)
            .map_err(SandboxStoreError::Corrupt)?,
        "retirement_seal.receipt": {"$type": "object"},
        (super::super::sandbox_claims::FIELD): {"$exists": false},
        "$expr": {"$lte": [deadline, "$$NOW"]},
    }]}))
}

#[cfg(test)]
mod tests;
