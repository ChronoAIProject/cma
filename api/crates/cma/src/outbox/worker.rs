use futures_util::{stream, StreamExt};
use layer2_core::OutboxStatus;
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{watch, Notify},
    task::{JoinHandle, JoinSet},
    time::{self, Instant},
};

pub(crate) use super::channel::{
    ChannelDebtAuthority, ChannelEffects, QualifiedChannelDebt, QualifiedChannelTarget,
};
use super::{
    channel::deliver_channels,
    credential::{self, CredentialFailure, CredentialSettlement, ExactKeyRetirement},
    home::{HomeRelease, HomeReleaseFailure},
    metrics,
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

const CLAIM_LIMIT: u16 = 32;
const EXTERNAL_LIMIT: usize = 16;
const CLAIM_DURATION: Duration = Duration::from_secs(30);
const EFFECT_TIMEOUT: Duration = Duration::from_secs(20);
const POLL_PERIOD: Duration = Duration::from_secs(1);
const IDLE_POLL_PERIOD: Duration = Duration::from_secs(10);
const LATE_MINT_PATROL_PERIOD: Duration = Duration::from_secs(10);
const HOME_GC_FAST_POLL_ATTEMPTS: u64 = 30;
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
    if idle {
        IDLE_POLL_PERIOD
    } else {
        POLL_PERIOD
    }
}

async fn run(
    deps: &Arc<OutboxDependencies>,
    passes: &mut JoinSet<Result<bool, WriterError>>,
    inventories: &mut JoinSet<Option<InventoryTask>>,
    activity: Activity,
    shutdown: watch::Receiver<bool>,
    first_patrol: Instant,
) {
    let mut next_poll = first_patrol.max(Instant::now());
    let (mut pass_idle, mut inv_idle, mut wake_while_busy) = (false, false, false);
    let mut next_late_mint_patrol = next_poll;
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
                let had_work = match result {
                    Some(Ok(Ok(had_work))) => had_work,
                    _ => {
                        tracing::warn!("Outbox pass stopped with durable debt still recoverable");
                        true
                    }
                };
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
            passes.spawn(async move { pass(&deps, &view, &shutdown, run_late_mint).await });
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

async fn pass(
    deps: &OutboxDependencies,
    view: &ShardView,
    shutdown: &watch::Receiver<bool>,
    run_late_mint: bool,
) -> Result<bool, WriterError> {
    let Some(scope) = view.work_scope() else {
        return Ok(false);
    };
    let bucket_is_current = |bucket| {
        !*shutdown.borrow()
            && shutdown.has_changed().is_ok()
            && deps
                .routing
                .snapshot(Instant::now())
                .is_some_and(|current| {
                    current.placement_revision() == scope.placement_revision
                        && current.my_assigned_buckets().binary_search(&bucket).is_ok()
                })
    };
    let had_due = run_batch(&deps.store, scope.buckets, now_ms(), |row| async move {
        let is_current = || bucket_is_current(row.shard_id);
        let result = attempt_with_outcome(
            &deps.store,
            &row,
            scope.member_instance_id,
            &is_current,
            async |claim| {
                let expires_at_ms = claim.expires_at_ms;
                let claim_current = || is_current() && now_ms() < expires_at_ms;
                dispatch(deps, &row, claim, &claim_current).await
            },
            now_ms,
        )
        .await;
        match result {
            Ok(Some(elapsed)) => {
                metrics::settled(row.kind, elapsed);
                deps.retirement_wake.notify_one();
            }
            Err(_) => tracing::warn!(
                kind = row.kind.as_str(),
                "Outbox claim write failed and remains recoverable"
            ),
            Ok(None) => {}
        }
    })
    .await?;
    if run_late_mint {
        let member = scope.member_instance_id;
        super::late_mint_patrol::run_pass(deps, scope.buckets, member, &bucket_is_current, now_ms)
            .await?;
    }
    Ok(had_due)
}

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
    let rows = store.due_in(buckets, at_ms, CLAIM_LIMIT).await?;
    let had_due = !rows.is_empty();
    stream::iter(rows)
        .map(run)
        .buffer_unordered(EXTERNAL_LIMIT)
        .for_each(|()| async {})
        .await;
    Ok(had_due)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Failure {
    Retry(AttemptError),
    Permanent(AttemptError),
    CustodyLost,
}

impl From<CredentialFailure> for Failure {
    fn from(failure: CredentialFailure) -> Self {
        match failure {
            CredentialFailure::Retry(error) => Self::Retry(error),
            CredentialFailure::Permanent(error) => Self::Permanent(error),
            CredentialFailure::CustodyLost => Self::CustodyLost,
        }
    }
}

enum DispatchOutcome {
    Finish(AttemptResult),
    AlreadySettledInTx(WriteDisposition),
}

#[cfg(test)]
async fn attempt(
    store: &OutboxDebtStore,
    row: &DebtCandidate,
    member: &str,
    is_current: &(dyn Fn() -> bool + Send + Sync),
    effect: impl AsyncFnOnce(&ClaimToken) -> Result<AttemptResult, Failure>,
    clock: impl Fn() -> i64,
) -> Result<Option<Duration>, WriterError> {
    let run = async |claim: &mut ClaimToken| effect(&*claim).await.map(DispatchOutcome::Finish);
    attempt_with_outcome(store, row, member, is_current, run, clock).await
}

async fn attempt_with_outcome(
    store: &OutboxDebtStore,
    row: &DebtCandidate,
    member: &str,
    is_current: &(dyn Fn() -> bool + Send + Sync),
    effect: impl AsyncFnOnce(&mut ClaimToken) -> Result<DispatchOutcome, Failure>,
    clock: impl Fn() -> i64,
) -> Result<Option<Duration>, WriterError> {
    if !is_current() {
        return Ok(None);
    }
    let started = clock();
    let expiry = add_duration(started, CLAIM_DURATION);
    let ClaimOutcome::Claimed(mut claim) = store.claim_in(row, member, started, expiry).await?
    else {
        return Ok(None);
    };
    if !is_current() || clock() >= claim.expires_at_ms {
        return Ok(None);
    }
    // The exact claimed row decides; the discovery payload may predate it.
    let result = match claim.invalid() {
        Some(error) => Err(Failure::Permanent(error)),
        None => {
            let budget = remaining(claim.expires_at_ms, clock()).min(EFFECT_TIMEOUT);
            time::timeout(budget, effect(&mut claim))
                .await
                .unwrap_or(Err(Failure::Retry(AttemptError::Unavailable)))
        }
    };
    if !is_current() {
        return Ok(None);
    }
    let finished = clock();
    let result = match result {
        Ok(DispatchOutcome::AlreadySettledInTx(committed)) => {
            metrics::claim_completed(&claim, started, finished, &committed);
            return Ok(settled_elapsed(committed, started, finished));
        }
        Ok(DispatchOutcome::Finish(result)) => result.clamp_retry_due(finished.saturating_add(1)),
        Err(Failure::Retry(error)) => retry_at(finished, row.attempts, error),
        Err(Failure::Permanent(error)) => AttemptResult::DeadLetter { error },
        Err(Failure::CustodyLost) => return Ok(None),
    };
    let committed = store.finish_claim(&claim, result, finished).await?;
    metrics::claim_completed(&claim, started, finished, &committed);
    Ok(settled_elapsed(committed, started, finished))
}

fn settled_elapsed(committed: WriteDisposition, started: i64, finished: i64) -> Option<Duration> {
    (committed == WriteDisposition::Applied(OutboxStatus::Settled))
        .then(|| remaining(finished, started))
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
            res.map_err(Failure::from).map(DispatchOutcome::Finish)
        }
        DebtPayload::MigratedCredential {
            mint: Some(mint),
            key_ids,
            unobserved: false,
        } if key_ids.is_empty() => {
            let targets = std::slice::from_ref(mint);
            let res = credential::deliver(creds, &deps.store, row, targets, current).await;
            res.map_err(Failure::from).map(DispatchOutcome::Finish)
        }
        DebtPayload::MigratedCredential { .. } => {
            Err(Failure::Retry(AttemptError::ProofUnavailable))
        }
        DebtPayload::Channels(targets) => {
            deliver_channels(deps.channels.as_ref(), row, targets, current)
                .await
                .map(DispatchOutcome::Finish)
        }
        DebtPayload::Home(_)
        | DebtPayload::HomeReservation(_)
        | DebtPayload::HomeGroup(_)
        | DebtPayload::MigratedHome(_) => match deps.home_release.settle(row, claim, current).await
        {
            Ok(result) => Ok(DispatchOutcome::Finish(result)),
            Err(HomeReleaseFailure::Retry(AttemptError::Unavailable))
                if row.attempts < HOME_GC_FAST_POLL_ATTEMPTS =>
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
                PoolClaimCleanupOutcome::Retry(AttemptError::Unavailable)
                    if row.attempts < HOME_GC_FAST_POLL_ATTEMPTS =>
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

fn retry_at(at_ms: i64, attempts: u64, error: AttemptError) -> AttemptResult {
    const SECONDS: [u64; 6] = [1, 2, 5, 15, 30, 60];
    let delay = Duration::from_secs(SECONDS[attempts.min(5) as usize]);
    AttemptResult::Retry {
        next_attempt_at_ms: add_duration(at_ms, delay),
        error,
    }
}

fn add_duration(at_ms: i64, duration: Duration) -> i64 {
    at_ms.saturating_add(i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
}

fn remaining(until_ms: i64, at_ms: i64) -> Duration {
    Duration::from_millis(until_ms.saturating_sub(at_ms).max(0) as u64)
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
