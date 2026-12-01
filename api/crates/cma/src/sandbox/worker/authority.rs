use super::scheduling::placement_accepts;
use super::{SandboxWorker, WORK_BATCH_SIZE};
use crate::agent_manager::shard_router::DispatchRouting;
use layer2_core::agent_ownership::{ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::store::{
    ClaimedWork, SandboxStoreError, SandboxWorkerStore, WorkAuthority, WORK_LEASE_SECONDS,
};
use layer2_core::{rfc3339_at, SandboxId};
use std::time::{Duration, SystemTime};
use tokio::time::Instant;

impl SandboxWorker {
    pub(super) async fn run_retired_purges(
        &self,
        routing: &DispatchRouting,
        scope: &WorkScope<'_>,
        now: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        let Some(retirements) = self.sealed_retirements.get() else {
            return Ok(0);
        };
        let store = &retirements.store;
        let at = rfc3339_at(now);
        let rows = {
            let mut cursor = retirements.purge_cursor.lock().await;
            let after = cursor.as_ref().filter(|after| scope.accepts_cursor(after));
            let rows = store
                .due_retired_purges(scope, after, WORK_BATCH_SIZE, &at)
                .await?;
            *cursor = rows
                .last()
                .filter(|_| rows.len() == usize::from(WORK_BATCH_SIZE))
                .map(|row| ScopedCursor {
                    placement_revision: scope.placement_revision,
                    after: row.sandbox_id.clone(),
                });
            rows
        };
        let mut purged = 0;
        let mut first_error = None;
        for row in rows {
            let candidate = ScopedCandidate {
                id: row.sandbox_id.clone(),
                sandbox_id: row.sandbox_id,
                shard_id: row.shard_id,
                placement_revision: scope.placement_revision,
            };
            if !placement_accepts(routing, &candidate) {
                continue;
            }
            let Some(_slot) = self.scoped_inflight.reserve(&candidate.id) else {
                continue;
            };
            let started = Instant::now();
            let claim_now = SystemTime::now();
            let expiry = purge_claim_expiry(claim_now)?;
            let claimed = match store
                .claim_sandbox_work(
                    &candidate.id,
                    scope.member_instance_id,
                    rfc3339_at(claim_now),
                    expiry,
                )
                .await
            {
                Ok(Some(claimed)) => claimed,
                Ok(None) | Err(SandboxStoreError::Conflict | SandboxStoreError::NotFound) => {
                    continue
                }
                Err(error) => {
                    first_error.get_or_insert(error);
                    continue;
                }
            };
            if claimed.owner != row.owner || claimed.operation_lease() != Some(&row.op_lease) {
                continue;
            }
            let authority =
                WorkAuthority::new(ClaimedWork::Sandbox(Box::new(claimed.clone())), started);
            let result = authority
                .run(
                    store.purge_sandbox(&claimed.id, claimed.revision, &at),
                    || async {
                        if !placement_accepts(routing, &candidate) {
                            return Ok(None);
                        }
                        let now = SystemTime::now();
                        store
                            .renew_sandbox_authority(
                                &claimed,
                                &rfc3339_at(now),
                                &purge_claim_expiry(now)?,
                            )
                            .await
                    },
                )
                .await;
            match result {
                Ok(()) => purged += 1,
                Err(SandboxStoreError::Conflict | SandboxStoreError::NotFound) => {}
                Err(error) => {
                    first_error.get_or_insert(error);
                }
            }
        }
        first_error.map_or(Ok(purged), Err)
    }
}

fn purge_claim_expiry(now: SystemTime) -> Result<String, SandboxStoreError> {
    now.checked_add(Duration::from_secs(WORK_LEASE_SECONDS))
        .map(rfc3339_at)
        .ok_or(SandboxStoreError::InvalidTransaction(
            "Sandbox purge claim time is out of range",
        ))
}
