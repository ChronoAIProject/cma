//! Scoped discovery and renewable custody for the numbered retirement grace sweep.
use layer2_core::agent_ownership::{ScopedCursor, WorkScope};
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::{SandboxStore, SandboxStoreError};
use layer2_core::sandbox::{Sandbox, SandboxStatus};
use layer2_core::SandboxId;
use mongodb::bson::{doc, DateTime, Document};

use super::{purge_due, purge_rules, PurgeError, PurgeOutcome};
use crate::store::{
    sandbox_mongo::{
        commit_transaction, is_transient, start_transaction, CommitOutcome, MongoSandboxStore,
        TRANSACTION_ATTEMPTS,
    },
    sandbox_worker_store::purge_in_transaction,
    transaction_terminal::GuardedTerminal as _,
    work_schema::admitted::{RetirementPage, SealedRetirement},
};

impl MongoSandboxStore {
    pub(crate) async fn due_retired_purges(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
        now: &str,
    ) -> Result<RetirementPage, SandboxStoreError> {
        let filter = doc! {
            "status": "retired",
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
        self.retirement_page(
            scope,
            after,
            limit,
            crate::store::work_schema::query(filter),
        )
        .await
    }

    // formal: core — Require the proved purge admission and resolve an unknown commit only with observed absence. | MongoDB commit labels and bounded transaction attempts | Preserve the driver error and retry only a confirmed transient transaction. | store::account_erasure::retirement_deferral::purge_rules::unknown_purge_action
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
        if !purge_rules::purge_is_admitted(
            expected_revision,
            sandbox.revision,
            sandbox.status == SandboxStatus::Retired,
            sandbox.credential.revoke_debt.is_empty(),
            purge_due(&sandbox, now),
        ) {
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
                    let action = match purge_rules::unknown_purge_action(outcome, None) {
                        purge_rules::UnknownPurgeAction::ReadSandbox => {
                            let present = self.get_sandbox(id).await?.is_some();
                            purge_rules::unknown_purge_action(outcome, Some(present))
                        }
                        action => action,
                    };
                    return match action {
                        purge_rules::UnknownPurgeAction::Confirmed => Ok(PurgeOutcome::Purged),
                        purge_rules::UnknownPurgeAction::Unresolved
                        | purge_rules::UnknownPurgeAction::ReadSandbox => {
                            Err(SandboxStoreError::Unavailable(format!(
                                "sandbox purge commit remained unknown: {error}"
                            )))
                        }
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

// formal: core — Use the checked owner, retired state and exact retained lease before constructing the due claim. | ActiveOpLease equality and BSON | Compare the complete decoded lease and write the returned deadline in the retained compare-and-set. | store::account_erasure::retirement_deferral::purge_rules::retired_claim_deadline
pub(in crate::store) fn retired_purge_claim(
    sandbox: &Sandbox,
    retirement: &SealedRetirement,
    mut work: Document,
) -> Result<Option<Document>, SandboxStoreError> {
    let lease = &retirement.op_lease;
    let Some(purge_after) = purge_rules::retired_claim_deadline(
        sandbox.status == SandboxStatus::Retired,
        sandbox.owner.as_str(),
        retirement.owner.as_str(),
        sandbox.operation_lease() == Some(lease),
        lease.op_kind == MajorOpKind::RetireSandbox,
        sandbox.purge_after.as_deref(),
    ) else {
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
