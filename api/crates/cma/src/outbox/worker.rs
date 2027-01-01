#[cfg(test)]
use cma_sandbox_ops::outbox_pass::CLAIM_LIMIT;
#[cfg(test)]
use cma_sandbox_ops::outbox_rules::{
    outbox_remaining, outbox_retry_delay, outbox_settlement_elapsed,
};
use cma_sandbox_ops::{
    outbox_attempt::{run_attempt, AttemptEffect, AttemptPort, EffectOutcome},
    outbox_metrics as metrics,
    outbox_rules::{outbox_deadline, outbox_poll_seconds},
};
use layer2_core::OutboxStatus;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{watch, Notify},
    task::{JoinHandle, JoinSet},
    time::{self, Instant},
};

use super::{
    credential::{self, CredentialFailure, CredentialSettlement, ExactKeyRetirement},
    home::{HomeRelease, HomeReleaseFailure},
    pool_claim_cleanup::{PoolClaimCleanupEffects, PoolClaimCleanupOutcome},
};
use crate::{
    agent_manager::shard_router::{DispatchRouting, ShardView},
    auth::keys::KeyIssuer,
    sandbox::OwnerTokenSource,
    store::outbox_debts::{
        AttemptError, AttemptResult, ClaimOutcome, ClaimToken, DebtCandidate, DebtPayload,
        OutboxDebtStore, OutboxInventory, WriteDisposition, WriterError,
    },
    worker_supervision::{self, Activity},
};
pub(crate) use channel_port::{
    ChannelDebtAuthority, ChannelEffects, QualifiedChannelDebt, QualifiedChannelTarget,
};

#[path = "worker/channel_port.rs"]
mod channel_port;

#[path = "worker/pass_port.rs"]
mod pass;
pub(super) use pass::pass;

const POLL_PERIOD: Duration = Duration::from_secs(1);
const IDLE_POLL_PERIOD: Duration = Duration::from_secs(10);
const LATE_MINT_PATROL_PERIOD: Duration = Duration::from_secs(10);
const PASS_DRAIN_TIMEOUT: Duration = Duration::from_secs(3);

pub(crate) struct OutboxDependencies {
    pub store: OutboxDebtStore,
    pub routing: DispatchRouting,
    pub wake: Arc<Notify>,
    pub retirement_wake: Arc<Notify>,
    pub activity: Activity,
    pub credentials: Option<CredentialEffects>,
    pub channels: Option<ChannelEffects>,
    pub home_release: HomeRelease,
    pub pool_claim_cleanup: Option<PoolClaimCleanupEffects>,
}

pub(crate) struct CredentialEffects {
    pub issuer: Arc<KeyIssuer>,
    pub grants: Arc<dyn OwnerTokenSource>,
    pub exact_keys: Option<Arc<dyn ExactKeyRetirement>>,
    pub settlement: CredentialSettlement,
    /// Whether an owner's later reauthorization may revive a debt parked for
    /// it. Without it, such a debt is held for an explicit operator resume.
    pub reauthorization_recovery: bool,
}

pub(crate) struct OutboxWorker;

impl OutboxWorker {
    pub(crate) fn spawn(
        dependencies: OutboxDependencies,
        shutdown: watch::Receiver<bool>,
    ) -> JoinHandle<()> {
        Self::spawn_at(dependencies, shutdown, Instant::now())
    }

    fn spawn_at(
        dependencies: OutboxDependencies,
        shutdown: watch::Receiver<bool>,
        first_patrol: Instant,
    ) -> JoinHandle<()> {
        let activity = dependencies.activity.clone();
        worker_supervision::spawn(
            (Arc::new(dependencies), JoinSet::new(), JoinSet::new()),
            activity,
            shutdown,
            move |(deps, passes, inventories), activity, shutdown| {
                Box::pin(run(
                    deps,
                    passes,
                    inventories,
                    activity,
                    shutdown,
                    first_patrol,
                ))
            },
            |(_, passes, inventories)| {
                Box::pin(async move {
                    metrics::invalidate();
                    inventories.shutdown().await;
                    let drain = async { while passes.join_next().await.is_some() {} };
                    if time::timeout(PASS_DRAIN_TIMEOUT, drain).await.is_err() {
                        passes.shutdown().await;
                    }
                })
            },
        )
    }
}

type InventoryTask = (Arc<ShardView>, Vec<OutboxInventory>, i64);

fn inventory_idle(rows: &[OutboxInventory]) -> bool {
    !rows.iter().any(|r| {
        r.count > 0 && matches!(r.status, OutboxStatus::Pending | OutboxStatus::GuardPending)
    })
}

fn poll_period(idle: bool) -> Duration {
    Duration::from_secs(outbox_poll_seconds(idle))
}

type PassResult = (Option<String>, Result<bool, WriterError>);

async fn run(
    deps: &Arc<OutboxDependencies>,
    passes: &mut JoinSet<PassResult>,
    inventories: &mut JoinSet<Option<InventoryTask>>,
    activity: Activity,
    shutdown: watch::Receiver<bool>,
    first_patrol: Instant,
) {
    let mut next_poll = first_patrol.max(Instant::now());
    let (mut pass_idle, mut inv_idle, mut wake_while_busy) = (false, false, false);
    let mut next_late_mint_patrol = next_poll;
    let mut expiry_cursor = None;
    let mut published_revision = None;
    metrics::invalidate();
    loop {
        let period = poll_period(pass_idle && inv_idle && !wake_while_busy);
        let wait = next_poll.saturating_duration_since(Instant::now());
        activity.waiting(wait.max(POLL_PERIOD), "outbox_poll");
        let (scan, publish) = tokio::select! {
            biased;
            _ = crate::shutdown::signalled(shutdown.clone()) => return,
            result = inventories.join_next(), if !inventories.is_empty() => {
                let sample = result.and_then(Result::ok).flatten();
                inv_idle = sample.as_ref().is_some_and(|(_, rows, _)| inventory_idle(rows));
                let now = Instant::now();
                if !inv_idle {
                    next_poll = next_poll.min(now + POLL_PERIOD);
                } else if pass_idle && passes.is_empty() && !wake_while_busy {
                    next_poll = now + IDLE_POLL_PERIOD;
                }
                (false, sample)
            },
            result = passes.join_next(), if !passes.is_empty() => {
                let had_work = result
                    .and_then(Result::ok)
                    .and_then(|(cursor, result)| {
                        expiry_cursor = cursor;
                        result.ok()
                    })
                    .unwrap_or_else(|| {
                        tracing::warn!("Outbox pass stopped with durable debt still recoverable");
                        true
                    });
                let rescan = std::mem::take(&mut wake_while_busy);
                pass_idle = !had_work && !rescan;
                next_poll = Instant::now() + poll_period(pass_idle && inv_idle);
                (rescan, None)
            },
            _ = deps.wake.notified() => {
                (pass_idle, inv_idle) = (false, false);
                next_poll = Instant::now() + POLL_PERIOD;
                wake_while_busy |= !passes.is_empty();
                (true, None)
            },
            _ = time::sleep_until(next_poll) => {
                next_poll = Instant::now() + period;
                (true, None)
            },
        };
        activity.scheduled();
        let current = deps.routing.snapshot(Instant::now());
        let revision = current.as_ref().map(|view| view.placement_revision());
        if published_revision != revision {
            metrics::invalidate();
            published_revision = revision;
            (pass_idle, inv_idle) = (false, false);
            next_poll = next_poll.min(Instant::now() + POLL_PERIOD);
        }
        let Some(view) = current.filter(|view| !view.my_assigned_buckets().is_empty()) else {
            continue;
        };
        if let Some((sample, rows, at_ms)) = publish
            .filter(|(sample, _, _)| sample.placement_revision() == view.placement_revision())
        {
            let rem = sample
                .valid_until()
                .saturating_duration_since(Instant::now());
            let valid_until_ms =
                add_duration(now_ms(), rem).min(add_duration(at_ms, metrics::INVENTORY_MAX_AGE));
            if valid_until_ms > now_ms() {
                metrics::publish(&rows, at_ms, valid_until_ms);
            }
        }
        if scan && passes.is_empty() {
            let now = Instant::now();
            let run_late_mint = now >= next_late_mint_patrol;
            if run_late_mint {
                next_late_mint_patrol = now + LATE_MINT_PATROL_PERIOD;
            }
            let (deps, view, shutdown) = (Arc::clone(deps), Arc::clone(&view), shutdown.clone());
            // The existing inventory shortens the poll when a guard appears.
            let check_refills = !inv_idle && deps.pool_claim_cleanup.is_some();
            let mut cursor = expiry_cursor.take();
            passes.spawn(async move {
                let result = pass(
                    &deps,
                    &view,
                    &shutdown,
                    run_late_mint,
                    check_refills,
                    &mut cursor,
                )
                .await;
                (cursor, result)
            });
        }
        if scan && inventories.is_empty() {
            let (sampled_at_ms, store) = (now_ms(), deps.store.clone());
            inventories.spawn(async move {
                let fut = store.unsettled_inventory(view.my_assigned_buckets());
                let rows = time::timeout(metrics::INVENTORY_MAX_AGE, fut)
                    .await
                    .ok()?
                    .ok()?;
                Some((view, rows, sampled_at_ms))
            });
        }
    }
}

#[cfg(test)]
async fn run_batch<F, R>(
    store: &OutboxDebtStore,
    buckets: &[u16],
    at_ms: i64,
    run: F,
) -> Result<bool, WriterError>
where
    F: FnMut(DebtCandidate) -> R,
    R: std::future::Future<Output = ()>,
{
    use cma_sandbox_ops::outbox_pass::dispatch_due_candidates;
    let rows = store.due_in(buckets, at_ms, CLAIM_LIMIT).await?;
    Ok(dispatch_due_candidates(rows, run).await)
}

pub(super) type Failure = cma_sandbox_ops::outbox_attempt::EffectFailure<AttemptError>;
type DispatchOutcome = EffectOutcome<AttemptResult, WriteDisposition>;

// formal: no decision — Carry the original failure variant and error into the worker's effect type.
pub(super) fn credential_effect_failure(failure: CredentialFailure) -> Failure {
    match failure {
        CredentialFailure::Retry(error) => Failure::Retry(error),
        CredentialFailure::Permanent(error) => Failure::Permanent(error),
        CredentialFailure::CustodyLost => Failure::CustodyLost,
    }
}

#[cfg(test)]
struct FixtureAttempt<F>(F);

#[cfg(test)]
impl<F, R> AttemptEffect<OutboxDebtStore> for FixtureAttempt<F>
where
    F: FnOnce(&ClaimToken) -> R,
    R: std::future::Future<Output = Result<AttemptResult, Failure>> + Send,
{
    fn execute(
        self,
        claim: &mut ClaimToken,
    ) -> impl std::future::Future<Output = Result<DispatchOutcome, Failure>> + Send {
        let future = (self.0)(claim);
        async move { future.await.map(DispatchOutcome::Finish) }
    }
}

#[cfg(test)]
async fn attempt<F>(
    store: &OutboxDebtStore,
    row: &DebtCandidate,
    member: &str,
    is_current: &(dyn Fn() -> bool + Send + Sync),
    effect: impl FnOnce(&ClaimToken) -> F,
    clock: impl Fn() -> i64,
) -> Result<Option<Duration>, WriterError>
where
    F: std::future::Future<Output = Result<AttemptResult, Failure>> + Send,
{
    run_attempt(
        store,
        row,
        member,
        is_current,
        FixtureAttempt(effect),
        clock,
    )
    .await
}

struct DispatchEffect<'a> {
    deps: &'a OutboxDependencies,
    row: &'a DebtCandidate,
    is_current: &'a (dyn Fn() -> bool + Send + Sync),
}

impl AttemptEffect<OutboxDebtStore> for DispatchEffect<'_> {
    async fn execute(self, claim: &mut ClaimToken) -> Result<DispatchOutcome, Failure> {
        let expires_at_ms = claim.expires_at_ms;
        let claim_current = || {
            (self.is_current)()
                && cma_sandbox_ops::outbox_rules::outbox_claim_live(now_ms(), expires_at_ms)
        };
        dispatch(self.deps, self.row, claim, &claim_current).await
    }
}

#[async_trait::async_trait]
impl AttemptPort for OutboxDebtStore {
    type Candidate = DebtCandidate;
    type Claim = ClaimToken;
    type Result = AttemptResult;
    type Error = WriterError;
    type Refusal = AttemptError;
    type Write = WriteDisposition;

    async fn claim(
        &self,
        row: &DebtCandidate,
        member: &str,
        started: i64,
        expiry: i64,
    ) -> Result<Option<ClaimToken>, WriterError> {
        match self.claim_in(row, member, started, expiry).await? {
            ClaimOutcome::Claimed(claim) => Ok(Some(claim)),
            ClaimOutcome::Isolated(_) | ClaimOutcome::Superseded => Ok(None),
        }
    }

    fn expires(claim: &ClaimToken) -> i64 {
        claim.expires_at_ms
    }

    fn invalid(claim: &ClaimToken) -> Option<AttemptError> {
        claim.invalid()
    }

    fn unavailable() -> AttemptError {
        AttemptError::Unavailable
    }

    fn attempts(row: &DebtCandidate) -> u64 {
        row.attempts
    }

    fn retry(error: AttemptError, next_attempt_at_ms: i64) -> AttemptResult {
        AttemptResult::Retry {
            next_attempt_at_ms,
            error,
        }
    }

    fn dead_letter(error: AttemptError) -> AttemptResult {
        AttemptResult::DeadLetter { error }
    }

    fn clamp(result: AttemptResult, min_due: i64) -> AttemptResult {
        result.clamp_retry_due(min_due)
    }

    async fn finish(
        &self,
        claim: &ClaimToken,
        result: AttemptResult,
        finished: i64,
    ) -> Result<WriteDisposition, WriterError> {
        self.finish_claim(claim, result, finished).await
    }

    fn completed(claim: &ClaimToken, started: i64, finished: i64, disposition: &WriteDisposition) {
        cma_sandbox_ops::outbox_metrics::claim_completed(
            &claim.debt_key,
            claim.revision,
            started,
            finished,
            disposition,
        );
    }

    fn settled(disposition: WriteDisposition) -> bool {
        disposition == WriteDisposition::Applied(OutboxStatus::Settled)
    }
}

#[cfg(test)]
fn settled_elapsed(committed: WriteDisposition, started: i64, finished: i64) -> Option<Duration> {
    outbox_settlement_elapsed(
        committed == WriteDisposition::Applied(OutboxStatus::Settled),
        started,
        finished,
    )
    .map(Duration::from_millis)
}

fn fast_poll_retry() -> DispatchOutcome {
    DispatchOutcome::Finish(AttemptResult::Retry {
        next_attempt_at_ms: add_duration(now_ms(), POLL_PERIOD),
        error: AttemptError::Unavailable,
    })
}

async fn dispatch(
    deps: &OutboxDependencies,
    row: &DebtCandidate,
    claim: &mut ClaimToken,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<DispatchOutcome, Failure> {
    let creds = deps.credentials.as_ref();
    match &row.payload {
        DebtPayload::Credentials(targets) => {
            let res = credential::deliver(creds, &deps.store, row, targets, current).await;
            res.map_err(credential_effect_failure).map(DispatchOutcome::Finish)
        }
        DebtPayload::MigratedCredential {
            mint: Some(mint),
            key_ids,
            unobserved: false,
        } if key_ids.is_empty() => {
            let targets = std::slice::from_ref(mint);
            let res = credential::deliver(creds, &deps.store, row, targets, current).await;
            res.map_err(credential_effect_failure).map(DispatchOutcome::Finish)
        }
        DebtPayload::MigratedCredential { .. } => {
            Err(Failure::Retry(AttemptError::ProofUnavailable))
        }
        DebtPayload::Channels(targets) => {
            channel_port::deliver(deps.channels.as_ref(), row, targets, current)
                .await
                .map(DispatchOutcome::Finish)
        }
        DebtPayload::Home(_)
        | DebtPayload::HomeReservation(_)
        | DebtPayload::HomeGroup(_)
        | DebtPayload::MigratedHome(_) => match deps.home_release.settle(row, claim, current).await
        {
            Ok(result) => Ok(DispatchOutcome::Finish(result)),
            Err(HomeReleaseFailure::Retry(error))
                if cma_sandbox_ops::pool_cleanup_rules::pool_cleanup_fast_retry(
                    error == AttemptError::Unavailable,
                    row.attempts,
                ) =>
            {
                Ok(fast_poll_retry())
            }
            Err(HomeReleaseFailure::Retry(error)) => Err(Failure::Retry(error)),
            Err(HomeReleaseFailure::Permanent(error)) => Err(Failure::Permanent(error)),
            Err(HomeReleaseFailure::CustodyLost) => Err(Failure::CustodyLost),
        },
        DebtPayload::PoolClaimCleanup(payload) => {
            let cleanup = deps
                .pool_claim_cleanup
                .as_ref()
                .ok_or(Failure::Retry(AttemptError::Unavailable))?;
            let origin = row.origin.as_ref();
            match cleanup
                .execute(&deps.store, payload, origin, claim, current, now_ms())
                .await
            {
                PoolClaimCleanupOutcome::AlreadySettledInTx(disposition) => {
                    Ok(DispatchOutcome::AlreadySettledInTx(disposition))
                }
                PoolClaimCleanupOutcome::Retry(error)
                    if cma_sandbox_ops::pool_cleanup_rules::pool_cleanup_fast_retry(
                        error == AttemptError::Unavailable,
                        row.attempts,
                    ) =>
                {
                    Ok(fast_poll_retry())
                }
                PoolClaimCleanupOutcome::Retry(error) => Err(Failure::Retry(error)),
                PoolClaimCleanupOutcome::Permanent(error) => Err(Failure::Permanent(error)),
                PoolClaimCleanupOutcome::CustodyLost => Err(Failure::CustodyLost),
            }
        }
        DebtPayload::Invalid(error) => Err(Failure::Permanent(*error)),
    }
}

pub(super) fn digest<T: serde::Serialize + ?Sized>(value: &T) -> Result<String, Failure> {
    layer3_adapter::provider_request_digest(&value)
        .map_err(|_| Failure::Permanent(AttemptError::InvalidPayload))
}

#[cfg(test)]
fn retry_at(at_ms: i64, attempts: u64, error: AttemptError) -> AttemptResult {
    let delay = Duration::from_secs(outbox_retry_delay(attempts));
    AttemptResult::Retry {
        next_attempt_at_ms: add_duration(at_ms, delay),
        error,
    }
}

fn add_duration(at_ms: i64, duration: Duration) -> i64 {
    outbox_deadline(at_ms, duration.as_millis())
}

#[cfg(test)]
fn remaining(until_ms: i64, at_ms: i64) -> Duration {
    Duration::from_millis(outbox_remaining(until_ms, at_ms))
}

fn now_ms() -> i64 {
    mongodb::bson::DateTime::now().timestamp_millis()
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "worker_credential_lineage_tests.rs"]
mod credential_lineage_tests;
