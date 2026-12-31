//! Drive retired Sandbox purge under placement and renewable store authority.

use crate::retired_purge_rules::{
    remember_purge_failure, retired_purge_count, PurgeFailure, RetiredPurgeOutcome,
};
use layer2_core::agent_ownership::{ScopedCandidate, ScopedCursor, WorkScope};
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{
    ClaimedWork, SandboxStoreError, WorkAuthority, WorkLeaseGrant, WORK_LEASE_SECONDS,
};
use layer2_core::sandbox::Sandbox;
use layer2_core::SandboxId;
use std::time::{Duration, SystemTime};
use tokio::sync::Mutex;
use tokio::time::Instant;

pub struct RetiredPurgePage<Row> {
    pub rows: Vec<Row>,
    pub next: Option<ScopedCursor<SandboxId>>,
}

#[async_trait::async_trait]
pub trait RetiredPurgePort: Send + Sync {
    type Row: Send + Sync;
    type Reservation<'a>: Send
    where
        Self: 'a;

    async fn due(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
        now: &str,
    ) -> Result<RetiredPurgePage<Self::Row>, SandboxStoreError>;

    fn identity(row: &Self::Row) -> (&SandboxId, u16);
    fn placement_accepts(&self, candidate: &ScopedCandidate<SandboxId>) -> bool;
    fn reserve<'a>(&'a self, id: &'a SandboxId) -> Option<Self::Reservation<'a>>;

    async fn claim(
        &self,
        row: &Self::Row,
        holder: &str,
        now: &str,
        expires_at: &str,
    ) -> Result<Option<Sandbox>, SandboxStoreError>;

    async fn renew(
        &self,
        claimed: &Sandbox,
        now: &str,
        expires_at: &str,
    ) -> Result<Option<WorkLeaseGrant>, SandboxStoreError>;

    async fn purge(
        &self,
        id: &SandboxId,
        revision: u64,
        at: &str,
    ) -> Result<RetiredPurgeOutcome, SandboxStoreError>;
}

// formal: blocked — Await discovery, placement, claim, renewal and purge in order. retired_purge_count and remember_purge_failure reduce the original effect outcomes | retired_purge::claims_and_renews_in_order_and_preserves_the_page_cursor
pub async fn run<P: RetiredPurgePort>(
    port: &P,
    cursor: &Mutex<Option<ScopedCursor<SandboxId>>>,
    scope: &WorkScope<'_>,
    page_size: u16,
    now: SystemTime,
) -> Result<usize, SandboxStoreError> {
    let at = rfc3339_at(now);
    let rows = {
        let mut cursor = cursor.lock().await;
        let after = cursor.as_ref().filter(|after| scope.accepts_cursor(after));
        let page = port.due(scope, after, page_size, &at).await?;
        *cursor = page.next;
        page.rows
    };
    let mut purged = 0;
    let mut first_error = None;
    for row in rows {
        let (id, shard_id) = P::identity(&row);
        let candidate = ScopedCandidate {
            id: id.clone(),
            sandbox_id: id.clone(),
            shard_id,
            placement_revision: scope.placement_revision,
        };
        if !port.placement_accepts(&candidate) {
            continue;
        }
        let Some(_slot) = port.reserve(&candidate.id) else {
            continue;
        };
        let started = Instant::now();
        let claim_now = SystemTime::now();
        let claimed_at = rfc3339_at(claim_now);
        let expiry = purge_claim_expiry(claim_now)?;
        let claimed = match port
            .claim(&row, scope.member_instance_id, &claimed_at, &expiry)
            .await
        {
            Ok(Some(claimed)) => claimed,
            Ok(None) => continue,
            Err(error) => {
                record_failure(&mut first_error, error);
                continue;
            }
        };
        let authority =
            WorkAuthority::new(ClaimedWork::Sandbox(Box::new(claimed.clone())), started);
        let result = authority
            .run(port.purge(&claimed.id, claimed.revision, &at), || async {
                if !port.placement_accepts(&candidate) {
                    return Ok(None);
                }
                let now = SystemTime::now();
                port.renew(&claimed, &rfc3339_at(now), &purge_claim_expiry(now)?)
                    .await
            })
            .await;
        match result {
            Ok(outcome) => purged += retired_purge_count(outcome),
            Err(error) => record_failure(&mut first_error, error),
        }
    }
    first_error.map_or(Ok(purged), Err)
}

// formal: core — Project the concrete store error tag and retain the original payload when the rule selects it | retired_purge_rules::remember_purge_failure
fn record_failure(first_error: &mut Option<SandboxStoreError>, error: SandboxStoreError) {
    let failure = match error {
        SandboxStoreError::Conflict => PurgeFailure::Conflict,
        SandboxStoreError::NotFound => PurgeFailure::NotFound,
        _ => PurgeFailure::Other,
    };
    if remember_purge_failure(failure, first_error.is_some()) {
        *first_error = Some(error);
    }
}

// formal: blocked — Check the platform clock limit and serialize the expiry through the existing RFC 3339 formatter | retired_purge::claims_and_renews_in_order_and_preserves_the_page_cursor
fn purge_claim_expiry(now: SystemTime) -> Result<String, SandboxStoreError> {
    now.checked_add(Duration::from_secs(WORK_LEASE_SECONDS))
        .map(rfc3339_at)
        .ok_or(SandboxStoreError::InvalidTransaction(
            "Sandbox purge claim time is out of range",
        ))
}
