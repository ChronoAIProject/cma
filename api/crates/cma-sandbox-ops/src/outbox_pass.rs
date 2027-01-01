//! Run an outbox pass against the sampled work scope and the original custody ports.

use std::{future::Future, time::Duration};

use futures_util::{stream, StreamExt};
use layer2_core::agent_ownership::WorkScope;

use crate::outbox_rules::{outbox_pass_report, DueBatch, OutboxPassReport};

pub const CLAIM_LIMIT: u16 = 32;
const EXTERNAL_LIMIT: usize = 16;

pub type CurrentBucket<'a> = dyn Fn(u16) -> bool + Send + Sync + 'a;
pub type Current<'a> = dyn Fn() -> bool + Send + Sync + 'a;

#[async_trait::async_trait]
pub trait OutboxPassPort: Sync {
    type Candidate: Send + Sync;
    type Error: Send;

    fn now_ms(&self) -> i64;
    fn current_bucket(&self, placement_revision: u64, bucket: u16) -> bool;
    fn shard(candidate: &Self::Candidate) -> u16;

    async fn activate_refills(
        &self,
        scope: &WorkScope<'_>,
        current: &CurrentBucket<'_>,
        limit: u16,
        at: i64,
    ) -> Result<(), Self::Error>;

    fn refill_deferred(&self, error: &Self::Error);

    async fn settle_expired_credentials(
        &self,
        scope: &WorkScope<'_>,
        current: &CurrentBucket<'_>,
        limit: u16,
    );

    async fn due_candidates(
        &self,
        buckets: &[u16],
        at: i64,
        limit: u16,
    ) -> Result<Vec<Self::Candidate>, Self::Error>;

    async fn attempt(
        &self,
        candidate: &Self::Candidate,
        member: &str,
        current: &Current<'_>,
    ) -> Result<Option<Duration>, Self::Error>;

    fn settled(&self, candidate: &Self::Candidate, elapsed: Duration);
    fn claim_write_failed(&self, candidate: &Self::Candidate);

    async fn patrol(
        &self,
        scope: &WorkScope<'_>,
        current: &CurrentBucket<'_>,
    ) -> Result<(), Self::Error>;
}

// formal: blocked — Await the original refill, scoped claim and patrol effects. outbox_pass_report selects settlement and diagnostic effects for each actual attempt. | outbox_worker::outbox_pass_preserves_scope_order_and_settlement_wake
pub async fn run_pass<P: OutboxPassPort>(
    port: &P,
    scope: Option<WorkScope<'_>>,
    run_late_mint: bool,
    check_refills: bool,
) -> Result<bool, P::Error> {
    let Some(scope) = scope else {
        return Ok(false);
    };
    let bucket_is_current = |bucket| port.current_bucket(scope.placement_revision, bucket);
    if check_refills {
        if let Err(error) = port
            .activate_refills(&scope, &bucket_is_current, CLAIM_LIMIT, port.now_ms())
            .await
        {
            port.refill_deferred(&error);
        }
    }
    if run_late_mint {
        port.settle_expired_credentials(&scope, &bucket_is_current, CLAIM_LIMIT)
            .await;
    }
    let rows = port
        .due_candidates(scope.buckets, port.now_ms(), CLAIM_LIMIT)
        .await?;
    let member = scope.member_instance_id;
    let bucket_is_current = &bucket_is_current;
    let had_due = dispatch_due_candidates(rows, |row| async move {
        let current = || bucket_is_current(P::shard(&row));
        let result = port.attempt(&row, member, &current).await;
        match outbox_pass_report(result) {
            OutboxPassReport::Settled(elapsed) => port.settled(&row, elapsed),
            OutboxPassReport::ClaimWriteFailed => port.claim_write_failed(&row),
            OutboxPassReport::Quiet => {}
        }
    })
    .await;
    if run_late_mint {
        port.patrol(&scope, bucket_is_current).await?;
    }
    Ok(had_due)
}

// formal: blocked — Drain the original due candidates through the capped asynchronous buffer. | outbox_worker::outbox_pass_preserves_scope_order_and_settlement_wake
pub async fn dispatch_due_candidates<T, F, R>(rows: Vec<T>, run: F) -> bool
where
    F: FnMut(T) -> R,
    R: Future<Output = ()>,
{
    let had_due = matches!(
        crate::outbox_rules::outbox_due_batch(rows.len()),
        DueBatch::Due
    );
    stream::iter(rows)
        .map(run)
        .buffer_unordered(EXTERNAL_LIMIT)
        .for_each(|()| async {})
        .await;
    had_due
}
