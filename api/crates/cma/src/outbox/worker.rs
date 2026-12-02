use futures_util::{stream, StreamExt};
use layer2_core::{DerivedOpKey, OutboxStatus};
use std::{sync::Arc, time::Duration};
use tokio::{
    sync::{watch, Notify},
    task::{JoinHandle, JoinSet},
    time::{self, Instant, MissedTickBehavior},
};

use super::{
    credential::{
        CredentialFailure, CredentialRetirement, CredentialSettlement, ExactKeyRetirement,
    },
    home::{HomeRelease, HomeReleaseFailure},
    metrics,
};
use crate::{
    agent_manager::shard_router::{DispatchRouting, ShardView},
    auth::{keys::KeyIssuer, persistence::SecretValue},
    gateway::{
        unbind::{ConnectionCustody, QualifiedUnbind, UnbindAuthority, UnbindFailure},
        GatewayBots,
    },
    sandbox::OwnerTokenSource,
    store::outbox_debts::{
        AttemptError, AttemptResult, ClaimOutcome, ClaimToken, CredentialTarget, DebtCandidate,
        DebtPayload, OutboxDebtStore, UnbindTarget, WriteDisposition, WriterError,
    },
    worker_supervision::{self, Activity},
};

const CLAIM_LIMIT: u16 = 32;
const EXTERNAL_LIMIT: usize = 16;
const CLAIM_DURATION: Duration = Duration::from_secs(30);
const EFFECT_TIMEOUT: Duration = Duration::from_secs(20);
const POLL_PERIOD: Duration = Duration::from_secs(1);

pub(crate) struct QualifiedChannelDebt {
    pub owner: layer2_core::resource_access::ResourceOwner,
    pub grant: SecretValue,
    pub targets: Vec<QualifiedChannelTarget>,
}

pub(crate) struct QualifiedChannelTarget {
    pub original: UnbindTarget,
    pub connection: ConnectionCustody,
    pub requalified: Option<UnbindTarget>,
}

#[async_trait::async_trait]
pub(crate) trait ChannelDebtAuthority: Send + Sync {
    async fn qualify(
        &self,
        debt: &DebtCandidate,
        targets: &[UnbindTarget],
        after_version_conflict: bool,
    ) -> Result<QualifiedChannelDebt, UnbindFailure>;
}

pub(crate) struct OutboxDependencies {
    pub store: OutboxDebtStore,
    pub routing: DispatchRouting,
    pub wake: Arc<Notify>,
    pub retirement_wake: Arc<Notify>,
    pub activity: Activity,
    pub credentials: Option<CredentialEffects>,
    pub channels: Option<ChannelEffects>,
    pub home_release: HomeRelease,
}

pub(crate) struct CredentialEffects {
    pub issuer: Arc<KeyIssuer>,
    pub grants: Arc<dyn OwnerTokenSource>,
    pub exact_keys: Option<Arc<dyn ExactKeyRetirement>>,
    pub settlement: CredentialSettlement,
}

pub(crate) struct ChannelEffects {
    pub gateway: Arc<GatewayBots>,
    pub authority: Arc<dyn ChannelDebtAuthority>,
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
                    while passes.join_next().await.is_some() {}
                })
            },
        )
    }
}

type InventoryTask = (
    Arc<ShardView>,
    Vec<crate::store::outbox_debts::OutboxInventory>,
    i64,
);

async fn run(
    deps: &Arc<OutboxDependencies>,
    passes: &mut JoinSet<Result<(), WriterError>>,
    inventories: &mut JoinSet<Option<InventoryTask>>,
    activity: Activity,
    shutdown: watch::Receiver<bool>,
    first_patrol: Instant,
) {
    let mut ticker = time::interval_at(first_patrol.max(Instant::now()), POLL_PERIOD);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut published_revision = None;
    metrics::invalidate();
    loop {
        activity.waiting(POLL_PERIOD, "outbox_poll");
        let (scan, publish) = tokio::select! {
            biased;
            _ = crate::shutdown::signalled(shutdown.clone()) => return,
            result = inventories.join_next(), if !inventories.is_empty() => {
                (false, result.and_then(Result::ok).flatten())
            },
            result = passes.join_next(), if !passes.is_empty() => {
                if !matches!(result, Some(Ok(Ok(())))) {
                    tracing::warn!("Outbox pass stopped with durable debt still recoverable");
                }
                (false, None)
            },
            _ = deps.wake.notified() => (true, None),
            _ = ticker.tick() => (true, None),
        };
        activity.scheduled();
        let current = deps.routing.snapshot(Instant::now());
        let revision = current.as_ref().map(|view| view.placement_revision());
        if published_revision != revision {
            metrics::invalidate();
            published_revision = revision;
        }
        let Some(view) = current.filter(|view| !view.my_assigned_buckets().is_empty()) else {
            continue;
        };
        if let Some((sample, rows, at_ms)) = publish
            .filter(|(sample, _, _)| sample.placement_revision() == view.placement_revision())
        {
            let remaining = sample
                .valid_until()
                .saturating_duration_since(Instant::now());
            let valid_until_ms = add_duration(now_ms(), remaining)
                .min(add_duration(at_ms, metrics::INVENTORY_MAX_AGE));
            if valid_until_ms > now_ms() {
                metrics::publish(&rows, at_ms, valid_until_ms);
            }
        }
        if scan && passes.is_empty() {
            let deps = Arc::clone(deps);
            let view = Arc::clone(&view);
            let shutdown = shutdown.clone();
            passes.spawn(async move { pass(&deps, &view, &shutdown).await });
        }
        if scan && inventories.is_empty() {
            let sampled_at_ms = now_ms();
            let store = deps.store.clone();
            inventories.spawn(async move {
                let rows = time::timeout(
                    metrics::INVENTORY_MAX_AGE,
                    store.inventory(view.my_assigned_buckets()),
                )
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
) -> Result<(), WriterError> {
    let Some(scope) = view.work_scope() else {
        return Ok(());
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
    run_batch(&deps.store, scope.buckets, now_ms(), |row| async move {
        let is_current = || bucket_is_current(row.shard_id);
        let result = attempt(
            &deps.store,
            &row,
            scope.member_instance_id,
            &is_current,
            async |claim| {
                let claim_current = || is_current() && now_ms() < claim.expires_at_ms;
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
    .await
}

async fn run_batch<F, R>(
    store: &OutboxDebtStore,
    buckets: &[u16],
    at_ms: i64,
    run: F,
) -> Result<(), WriterError>
where
    F: FnMut(DebtCandidate) -> R,
    R: std::future::Future<Output = ()>,
{
    let rows = store.due_in(buckets, at_ms, CLAIM_LIMIT).await?;
    stream::iter(rows)
        .map(run)
        .buffer_unordered(EXTERNAL_LIMIT)
        .for_each(|()| async {})
        .await;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Failure {
    Retry(AttemptError),
    Permanent(AttemptError),
    CustodyLost,
}

async fn attempt(
    store: &OutboxDebtStore,
    row: &DebtCandidate,
    member: &str,
    is_current: &(dyn Fn() -> bool + Send + Sync),
    effect: impl AsyncFnOnce(&ClaimToken) -> Result<AttemptResult, Failure>,
    clock: impl Fn() -> i64,
) -> Result<Option<Duration>, WriterError> {
    if !is_current() {
        return Ok(None);
    }
    let started = clock();
    let expiry = add_duration(started, CLAIM_DURATION);
    let ClaimOutcome::Claimed(claim) = store.claim_in(row, member, started, expiry).await? else {
        return Ok(None);
    };
    if !is_current() || clock() >= claim.expires_at_ms {
        return Ok(None);
    }
    let result = match row.payload {
        DebtPayload::Invalid(error) => Err(Failure::Permanent(error)),
        _ => {
            let budget = remaining(claim.expires_at_ms, clock()).min(EFFECT_TIMEOUT);
            time::timeout(budget, effect(&claim))
                .await
                .unwrap_or(Err(Failure::Retry(AttemptError::Unavailable)))
        }
    };
    if !is_current() {
        return Ok(None);
    }
    let finished = clock();
    let result = match result {
        Ok(result) => result,
        Err(Failure::Retry(error)) => retry_at(finished, row.attempts, error),
        Err(Failure::Permanent(error)) => AttemptResult::DeadLetter { error },
        Err(Failure::CustodyLost) => return Ok(None),
    };
    let committed = store.finish_claim(&claim, result, finished).await?;
    metrics::claim_completed(&claim, started, finished, &committed);
    Ok(
        (committed == WriteDisposition::Applied(OutboxStatus::Settled))
            .then(|| remaining(finished, started)),
    )
}

async fn dispatch(
    deps: &OutboxDependencies,
    row: &DebtCandidate,
    claim: &ClaimToken,
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<AttemptResult, Failure> {
    match &row.payload {
        DebtPayload::Credentials(targets) => deliver_credentials(deps, row, targets, current).await,
        DebtPayload::MigratedCredential {
            mint: Some(mint),
            key_ids,
            unobserved: false,
        } if key_ids.is_empty() => {
            deliver_credentials(deps, row, std::slice::from_ref(mint), current).await
        }
        DebtPayload::MigratedCredential { .. } => {
            Err(Failure::Retry(AttemptError::ProofUnavailable))
        }
        DebtPayload::Channels(targets) => deliver_channels(deps, row, targets, current).await,
        DebtPayload::Home(_)
        | DebtPayload::HomeReservation(_)
        | DebtPayload::HomeGroup(_)
        | DebtPayload::MigratedHome(_) => deps
            .home_release
            .settle(row, claim, current)
            .await
            .map_err(|error| match error {
                HomeReleaseFailure::Retry(error) => Failure::Retry(error),
                HomeReleaseFailure::Permanent(error) => Failure::Permanent(error),
                HomeReleaseFailure::CustodyLost => Failure::CustodyLost,
            }),
        DebtPayload::Invalid(error) => Err(Failure::Permanent(*error)),
    }
}

async fn deliver_credentials(
    deps: &OutboxDependencies,
    row: &DebtCandidate,
    targets: &[CredentialTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<AttemptResult, Failure> {
    if targets.is_empty() {
        return Err(Failure::Permanent(AttemptError::InvalidPayload));
    }
    let credentials = deps
        .credentials
        .as_ref()
        .ok_or(Failure::Retry(AttemptError::Unavailable))?;
    let retirement = CredentialRetirement {
        issuer: &credentials.issuer,
        grants: credentials.grants.as_ref(),
        exact_keys: credentials.exact_keys.as_deref(),
        settlement: credentials.settlement,
    };
    let mut receipts = Vec::with_capacity(targets.len());
    for target in targets {
        let target_id = digest(target)?;
        let key = row.effect_key("revoke", &target_id);
        let receipt = retirement
            .retire_credential(&row.owner_id, target, key.as_ref(), current)
            .await
            .map_err(|error| match error {
                CredentialFailure::Retry(error) => Failure::Retry(error),
                CredentialFailure::Permanent(error) => Failure::Permanent(error),
                CredentialFailure::CustodyLost => Failure::CustodyLost,
            })?;
        receipts.push(receipt);
    }
    Ok(AttemptResult::Settled {
        evidence_id: digest(&receipts)?,
    })
}

async fn deliver_channels(
    deps: &OutboxDependencies,
    row: &DebtCandidate,
    targets: &[UnbindTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<AttemptResult, Failure> {
    let key = row
        .effect_key("unbind", &digest(targets)?)
        .ok_or(Failure::Retry(AttemptError::ProofUnavailable))?;
    let channels = deps
        .channels
        .as_ref()
        .ok_or(Failure::Retry(AttemptError::Unavailable))?;
    let evidence_id = match unbind(channels, row, targets, &key, current, false).await {
        Err(UnbindFailure::VersionConflict) => {
            unbind(channels, row, targets, &key, current, true).await
        }
        other => other,
    }
    .map_err(unbind_failure)?;
    Ok(AttemptResult::Settled { evidence_id })
}

async fn unbind(
    channels: &ChannelEffects,
    debt: &DebtCandidate,
    targets: &[UnbindTarget],
    key: &DerivedOpKey,
    current: &(dyn Fn() -> bool + Send + Sync),
    after_version_conflict: bool,
) -> Result<String, UnbindFailure> {
    if !current() {
        return Err(UnbindFailure::CustodyLost);
    }
    let qualified = channels
        .authority
        .qualify(debt, targets, after_version_conflict)
        .await?;
    let proofs: Vec<_> = qualified
        .targets
        .iter()
        .map(|target| QualifiedUnbind {
            target: &target.original,
            connection: target.connection,
            requalified: target
                .requalified
                .as_ref()
                .filter(|_| after_version_conflict),
        })
        .collect();
    if !current() {
        return Err(UnbindFailure::CustodyLost);
    }
    channels
        .gateway
        .unbind_targets(
            UnbindAuthority {
                debt_owner: &debt.owner_id,
                resource_owner: &qualified.owner,
                grant: &qualified.grant,
                qualified_targets: &proofs,
            },
            targets,
            key,
            current,
        )
        .await
}

fn unbind_failure(error: UnbindFailure) -> Failure {
    match error {
        UnbindFailure::Retry(error) => Failure::Retry(error),
        UnbindFailure::Permanent(error) => Failure::Permanent(error),
        UnbindFailure::CustodyLost => Failure::CustodyLost,
        UnbindFailure::VersionConflict => Failure::Retry(AttemptError::ProofUnavailable),
    }
}

fn digest<T: serde::Serialize + ?Sized>(value: &T) -> Result<String, Failure> {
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
