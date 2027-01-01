use super::{now_ms, run_attempt, DispatchEffect, OutboxDependencies};
use crate::agent_manager::shard_router::ShardView;
use crate::outbox::late_mint_patrol;
use crate::store::outbox_debts::{DebtCandidate, WriterError};
use cma_sandbox_ops::{
    outbox_metrics,
    outbox_pass::{run_pass, Current, CurrentBucket, OutboxPassPort},
};
use layer2_core::agent_ownership::WorkScope;
use std::time::Duration;
use tokio::{sync::watch, time::Instant};

pub(in crate::outbox) async fn pass(
    deps: &OutboxDependencies,
    view: &ShardView,
    shutdown: &watch::Receiver<bool>,
    run_late_mint: bool,
    check_refills: bool,
    expiry_cursor: &mut Option<String>,
) -> Result<bool, WriterError> {
    run_pass(
        &DispatchPass {
            deps,
            shutdown,
            expiry_cursor: tokio::sync::Mutex::new(expiry_cursor),
        },
        view.work_scope(),
        run_late_mint,
        check_refills,
    )
    .await
}

struct DispatchPass<'a> {
    deps: &'a OutboxDependencies,
    shutdown: &'a watch::Receiver<bool>,
    expiry_cursor: tokio::sync::Mutex<&'a mut Option<String>>,
}

#[async_trait::async_trait]
impl OutboxPassPort for DispatchPass<'_> {
    type Candidate = DebtCandidate;
    type Error = WriterError;

    fn now_ms(&self) -> i64 {
        now_ms()
    }

    fn current_bucket(&self, placement_revision: u64, bucket: u16) -> bool {
        !*self.shutdown.borrow()
            && self.shutdown.has_changed().is_ok()
            && self
                .deps
                .routing
                .snapshot(Instant::now())
                .is_some_and(|current| {
                    current.work_scope().is_some_and(|observed| {
                        observed.accepts_placement(placement_revision, bucket, bucket)
                    })
                })
    }

    fn shard(candidate: &DebtCandidate) -> u16 {
        candidate.shard_id
    }

    async fn activate_refills(
        &self,
        scope: &WorkScope<'_>,
        current: &CurrentBucket<'_>,
        limit: u16,
        at: i64,
    ) -> Result<(), WriterError> {
        self.deps
            .store
            .activate_abandoned_refills(scope.buckets, scope.member_instance_id, current, limit, at)
            .await
    }

    fn refill_deferred(&self, error: &WriterError) {
        tracing::warn!(%error, "Prepared refill guard recovery deferred");
    }

    async fn settle_expired_credentials(
        &self,
        scope: &WorkScope<'_>,
        current: &CurrentBucket<'_>,
        limit: u16,
    ) {
        let mut cursor = self.expiry_cursor.lock().await;
        match self
            .deps
            .store
            .settle_expired_credentials(scope.buckets, current, &mut cursor, limit)
            .await
        {
            Ok(0) => {}
            Ok(_) => self.deps.retirement_wake.notify_one(),
            Err(_) => tracing::warn!("Credential expiry patrol deferred"),
        }
    }

    async fn due_candidates(
        &self,
        buckets: &[u16],
        at: i64,
        limit: u16,
    ) -> Result<Vec<DebtCandidate>, WriterError> {
        self.deps.store.due_in(buckets, at, limit).await
    }

    async fn attempt(
        &self,
        candidate: &DebtCandidate,
        member: &str,
        current: &Current<'_>,
    ) -> Result<Option<Duration>, WriterError> {
        run_attempt(
            &self.deps.store,
            candidate,
            member,
            current,
            DispatchEffect {
                deps: self.deps,
                row: candidate,
                is_current: current,
            },
            now_ms,
        )
        .await
    }

    fn settled(&self, candidate: &DebtCandidate, elapsed: Duration) {
        outbox_metrics::settled(candidate.kind, elapsed);
        self.deps.retirement_wake.notify_one();
    }

    fn claim_write_failed(&self, candidate: &DebtCandidate) {
        tracing::warn!(
            kind = candidate.kind.as_str(),
            "Outbox claim write failed and remains recoverable"
        );
    }

    async fn patrol(
        &self,
        scope: &WorkScope<'_>,
        current: &CurrentBucket<'_>,
    ) -> Result<(), WriterError> {
        late_mint_patrol::run_pass(
            self.deps,
            scope.buckets,
            scope.member_instance_id,
            current,
            now_ms,
        )
        .await
    }
}
