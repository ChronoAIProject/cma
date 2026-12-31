use super::{placement_accepts, DispatchRouting, MongoSandboxStore, SandboxWorker};
use crate::sandbox::worker::{ClaimSlot, WORK_BATCH_SIZE};
use crate::store::{account_erasure::PurgeOutcome, SealedRetirement};
use cma_sandbox_ops::retired_purge::{self, RetiredPurgePage, RetiredPurgePort};
use cma_sandbox_ops::retired_purge_rules::RetiredPurgeOutcome;
use layer2_core::agent_ownership::{ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::sandbox::store::{SandboxStoreError, SandboxWorkerStore, WorkLeaseGrant};
use layer2_core::sandbox::Sandbox;
use layer2_core::SandboxId;
use std::time::SystemTime;

struct PurgePorts<'a> {
    worker: &'a SandboxWorker,
    routing: &'a DispatchRouting,
    store: &'a MongoSandboxStore,
}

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
        let port = PurgePorts {
            worker: self,
            routing,
            store: &retirements.store,
        };
        retired_purge::run(
            &port,
            &retirements.purge_cursor,
            scope,
            WORK_BATCH_SIZE,
            now,
        )
        .await
    }
}

#[async_trait::async_trait]
impl RetiredPurgePort for PurgePorts<'_> {
    type Row = SealedRetirement;
    type Reservation<'a>
        = ClaimSlot<'a>
    where
        Self: 'a;

    async fn due(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
        now: &str,
    ) -> Result<RetiredPurgePage<Self::Row>, SandboxStoreError> {
        let page = self
            .store
            .due_retired_purges(scope, after, limit, now)
            .await?;
        Ok(RetiredPurgePage {
            rows: page.rows,
            next: page.next,
        })
    }

    fn identity(row: &Self::Row) -> (&SandboxId, u16) {
        (&row.sandbox_id, row.shard_id)
    }

    fn placement_accepts(&self, candidate: &ScopedCandidate<SandboxId>) -> bool {
        placement_accepts(self.routing, candidate)
    }

    fn reserve<'a>(&'a self, id: &'a SandboxId) -> Option<Self::Reservation<'a>> {
        self.worker.scoped_inflight.reserve(id)
    }

    async fn claim(
        &self,
        row: &Self::Row,
        holder: &str,
        now: &str,
        expires_at: &str,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        self.store
            .claim_retired_purge(row, holder, now, expires_at)
            .await
    }

    async fn renew(
        &self,
        claimed: &Sandbox,
        now: &str,
        expires_at: &str,
    ) -> Result<Option<WorkLeaseGrant>, SandboxStoreError> {
        self.store
            .renew_sandbox_authority(claimed, now, expires_at)
            .await
    }

    async fn purge(
        &self,
        id: &SandboxId,
        revision: u64,
        at: &str,
    ) -> Result<RetiredPurgeOutcome, SandboxStoreError> {
        match self
            .store
            .purge_sandbox_with_outcome(id, revision, at)
            .await?
        {
            PurgeOutcome::Purged => Ok(RetiredPurgeOutcome::Purged),
            PurgeOutcome::Deferred => Ok(RetiredPurgeOutcome::Deferred),
        }
    }
}
