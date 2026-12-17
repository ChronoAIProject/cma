//! Post-settlement late-key patrol for DirectRevocation Mint debts.
//!
//! When `credential_retirement_receipts=false` (`CredentialSettlement::DirectRevocation`),
//! an unsettled Mint that settles empty after `DIRECT_MINT_QUIESCENCE_MS` (20s)
//! atomically hands off an active `late_mint_watch` on the settled `outbox_debts`
//! row. `OutboxWorker` patrols due watches with atomic claim leases across
//! restarts and replicas on bounded backoff (`[15s, 30s, 60s, 120s, 300s, 600s]`).
//! Each Mint target tracks its own status and durably persists observed exact
//! provider key IDs BEFORE the first DELETE so restart or rename cannot lose
//! exact keys; the watch closes ONLY when every target meets its closure
//! condition (`revoked` or `exhausted`).

use std::time::Duration;

use cma_am_auth::auth::keys::{valid_provider_key_id, KeyIssuerError};
use futures_util::{stream, StreamExt as _};
use tokio::time;

use super::{
    credential::{issuer_failure, listing_failure, CredentialFailure, CredentialSettlement},
    metrics,
    worker::{CredentialEffects, OutboxDependencies},
};
use crate::store::outbox_debts::{
    AttemptError, LateMintTargetStatus, LateMintWatchCandidate, LateMintWatchClaim,
    LateMintWatchOutcome, LateMintWatchTargetState, OutboxDebtStore, WriteDisposition, WriterError,
    LATE_MINT_WATCH_LEASE_MS,
};

const PATROL_CLAIM_LIMIT: u16 = 32;
const PATROL_EXTERNAL_LIMIT: usize = 16;
const PATROL_EFFECT_TIMEOUT: Duration = Duration::from_secs(20);
const PATROL_BACKOFF_SECONDS: [u64; 6] = [15, 30, 60, 120, 300, 600];

pub(super) async fn run_pass(
    deps: &OutboxDependencies,
    buckets: &[u16],
    member: &str,
    bucket_is_current: &(dyn Fn(u16) -> bool + Send + Sync),
    clock: fn() -> i64,
) -> Result<(), WriterError> {
    let Some(effects) = deps
        .credentials
        .as_ref()
        .filter(|effects| effects.settlement == CredentialSettlement::DirectRevocation)
    else {
        return Ok(());
    };
    let watches = deps
        .store
        .due_late_mint_watches_in(buckets, clock(), PATROL_CLAIM_LIMIT)
        .await?;
    stream::iter(watches)
        .map(|watch| async move {
            let is_current = || bucket_is_current(watch.shard_id);
            if let Err(error) = attempt_watch(
                &deps.store,
                effects,
                &watch,
                member,
                &is_current,
                clock,
                None,
            )
            .await
            {
                tracing::warn!(
                    debt_key = %watch.debt_key,
                    error = %error,
                    "Late-mint patrol watch update failed and remains recoverable"
                );
            }
        })
        .buffer_unordered(PATROL_EXTERNAL_LIMIT)
        .for_each(|()| async {})
        .await;
    Ok(())
}

#[derive(Clone, Copy)]
enum WatchStepError {
    GrantUnavailable,
    Transient(AttemptError),
    CustodyLost,
}

impl From<CredentialFailure> for WatchStepError {
    fn from(failure: CredentialFailure) -> Self {
        match failure {
            CredentialFailure::Retry(AttemptError::ReauthorizationRequired) => {
                Self::GrantUnavailable
            }
            CredentialFailure::Retry(error) | CredentialFailure::Permanent(error) => {
                Self::Transient(error)
            }
            CredentialFailure::CustodyLost => Self::CustodyLost,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct PatrolTuning {
    pub backoff_override_ms: Option<i64>,
    pub effect_timeout: Duration,
}

pub(crate) async fn attempt_watch(
    store: &OutboxDebtStore,
    effects: &CredentialEffects,
    watch: &LateMintWatchCandidate,
    member: &str,
    is_current: &(dyn Fn() -> bool + Send + Sync),
    clock: impl Fn() -> i64 + Send + Sync,
    backoff_override_ms: Option<i64>,
) -> Result<Option<WriteDisposition>, WriterError> {
    attempt_watch_with_tuning(
        store,
        effects,
        watch,
        member,
        is_current,
        clock,
        PatrolTuning {
            backoff_override_ms,
            effect_timeout: PATROL_EFFECT_TIMEOUT,
        },
    )
    .await
}

pub(crate) async fn attempt_watch_with_tuning(
    store: &OutboxDebtStore,
    effects: &CredentialEffects,
    watch: &LateMintWatchCandidate,
    member: &str,
    is_current: &(dyn Fn() -> bool + Send + Sync),
    clock: impl Fn() -> i64 + Send + Sync,
    tuning: PatrolTuning,
) -> Result<Option<WriteDisposition>, WriterError> {
    if !is_current() {
        return Ok(None);
    }
    let started = clock();
    let lease_until = started.saturating_add(LATE_MINT_WATCH_LEASE_MS);
    let Some(claim) = store
        .claim_late_mint_watch(watch, member, started, lease_until)
        .await?
    else {
        return Ok(None);
    };
    if !is_current() || clock() >= claim.lease_until_ms {
        return Ok(None);
    }
    let claim_current = || is_current() && clock() < claim.lease_until_ms;
    let remaining_ms =
        u64::try_from(claim.lease_until_ms.saturating_sub(clock()).max(0)).unwrap_or(0);
    let budget = Duration::from_millis(remaining_ms).min(tuning.effect_timeout);
    let step = time::timeout(
        budget,
        patrol_targets(store, effects, watch, &claim, &claim_current, &clock),
    )
    .await
    .unwrap_or(Err(WatchStepError::Transient(AttemptError::Unavailable)));
    if !is_current() {
        return Ok(None);
    }
    let finished = clock();
    let delay_ms = tuning
        .backoff_override_ms
        .unwrap_or_else(|| patrol_backoff_ms(watch.attempts));
    let (outcome, metric_label, finish_at) = match step {
        Ok(PatrolStep {
            targets,
            pre_read_ms,
            error: None,
        }) if targets.iter().all(LateMintWatchTargetState::is_closed) => {
            let revoked_keys = collect_revoked_keys(&targets);
            let closed_at = finished.max(pre_read_ms);
            if revoked_keys.is_empty() {
                tracing::info!(
                    debt_key = %watch.debt_key,
                    sandbox_id = %watch.sandbox_id,
                    attempts = watch.attempts + 1,
                    "Late-mint patrol horizon reached with confirming empty inventory"
                );
                (
                    LateMintWatchOutcome::Exhausted { targets },
                    "exhausted",
                    closed_at,
                )
            } else {
                tracing::warn!(
                    debt_key = %watch.debt_key,
                    sandbox_id = %watch.sandbox_id,
                    revoked_count = revoked_keys.len(),
                    "Late-mint patrol closed watch after revoking delayed provider key(s)"
                );
                (
                    LateMintWatchOutcome::Revoked {
                        targets,
                        revoked_keys,
                    },
                    "revoked",
                    closed_at,
                )
            }
        }
        Ok(PatrolStep {
            targets,
            error: None,
            ..
        }) => {
            let next_patrol_at_ms = finished
                .saturating_add(delay_ms)
                .min(watch.expires_at_ms)
                .max(finished.saturating_add(1));
            (
                LateMintWatchOutcome::Reschedule {
                    targets: Some(targets),
                    next_patrol_at_ms,
                    last_error: None,
                },
                "empty_rescheduled",
                finished,
            )
        }
        Ok(PatrolStep {
            targets,
            error: Some(err @ (WatchStepError::GrantUnavailable | WatchStepError::Transient(_))),
            ..
        }) => reschedule_error(watch, Some(targets), err, finished, delay_ms),
        Err(err @ (WatchStepError::GrantUnavailable | WatchStepError::Transient(_))) => {
            // On outer timeout or pre-step failure, update scheduling + error
            // WITHOUT overwriting any observed key IDs already checkpointed in MongoDB.
            reschedule_error(watch, None, err, finished, delay_ms)
        }
        Ok(PatrolStep {
            error: Some(WatchStepError::CustodyLost),
            ..
        })
        | Err(WatchStepError::CustodyLost) => return Ok(None),
    };
    let committed = store
        .finish_late_mint_watch(&claim, outcome, finish_at)
        .await?;
    if matches!(committed, WriteDisposition::Applied(_)) {
        metrics::late_mint_watch_completed(metric_label);
    }
    Ok(Some(committed))
}

fn reschedule_error(
    watch: &LateMintWatchCandidate,
    targets: Option<Vec<LateMintWatchTargetState>>,
    step_error: WatchStepError,
    finished: i64,
    delay_ms: i64,
) -> (LateMintWatchOutcome, &'static str, i64) {
    let (error, label, message) = match step_error {
        WatchStepError::GrantUnavailable => (
            AttemptError::ReauthorizationRequired,
            "grant_unavailable",
            "Late-mint patrol retained watch because owner grant is unavailable",
        ),
        WatchStepError::Transient(error) => (
            error,
            "provider_error",
            "Late-mint patrol retained watch after provider or store failure",
        ),
        WatchStepError::CustodyLost => unreachable!("custody loss returns early"),
    };
    tracing::warn!(
        debt_key = %watch.debt_key,
        sandbox_id = %watch.sandbox_id,
        attempts = watch.attempts + 1,
        error = ?error,
        "{message}"
    );
    (
        LateMintWatchOutcome::Reschedule {
            targets,
            next_patrol_at_ms: finished
                .saturating_add(delay_ms)
                .max(finished.saturating_add(1)),
            last_error: Some(error),
        },
        label,
        finished,
    )
}

fn collect_revoked_keys(targets: &[LateMintWatchTargetState]) -> Vec<String> {
    let mut keys: Vec<String> = targets
        .iter()
        .flat_map(|target| target.revoked_key_ids.iter().cloned())
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

struct PatrolStep {
    targets: Vec<LateMintWatchTargetState>,
    pre_read_ms: i64,
    error: Option<WatchStepError>,
}

async fn patrol_targets(
    store: &OutboxDebtStore,
    effects: &CredentialEffects,
    watch: &LateMintWatchCandidate,
    claim: &LateMintWatchClaim,
    is_current: &(dyn Fn() -> bool + Send + Sync),
    clock: &(dyn Fn() -> i64 + Send + Sync),
) -> Result<PatrolStep, WatchStepError> {
    if !is_current() {
        return Err(WatchStepError::CustodyLost);
    }
    // Sample server time BEFORE reading inventory so horizon exhaustion only
    // triggers when the confirming empty read BEGAN at or after `expires_at_ms`.
    let pre_read_ms = store
        .server_time_ms()
        .await
        .map_err(|_| WatchStepError::Transient(AttemptError::Unavailable))?;
    if !is_current() {
        return Err(WatchStepError::CustodyLost);
    }
    let grant = effects
        .grants
        .token_for(&watch.owner_id)
        .await
        .map_err(|_| WatchStepError::Transient(AttemptError::Unavailable))?
        .ok_or(WatchStepError::GrantUnavailable)?;
    if !is_current() {
        return Err(WatchStepError::CustodyLost);
    }
    let expected_provider = effects.issuer.provider_identity();
    let mut targets = watch.targets.clone();
    let mut first_error: Option<WatchStepError> = None;

    for idx in 0..targets.len() {
        if targets[idx].status != LateMintTargetStatus::Active {
            continue;
        }
        if targets[idx].provider_identity != expected_provider
            || matches!(targets[idx].mint_op_id.as_str(), "." | "..")
            || !valid_provider_key_id(&targets[idx].mint_op_id)
        {
            first_error.get_or_insert(WatchStepError::Transient(AttemptError::AuthorityMismatch));
            continue;
        }
        let discovered = match effects.issuer.owned_keys(grant.expose()).await {
            Ok(keys) => keys
                .into_iter()
                .filter(|owned| owned.credential_id == targets[idx].mint_op_id)
                .map(|owned| owned.id)
                .collect::<Vec<_>>(),
            Err(error) => {
                first_error.get_or_insert(listing_failure(error).into());
                continue;
            }
        };
        let mut merged = targets[idx].observed_key_ids.clone();
        merged.extend(discovered);
        merged.sort();
        merged.dedup();
        if merged != targets[idx].observed_key_ids {
            targets[idx].observed_key_ids = merged;
            // Durably persist observed exact key IDs BEFORE the first DELETE so
            // restart or key rename cannot lose exact keys.
            match store
                .persist_late_mint_observed_keys(claim, &targets, clock())
                .await
            {
                Ok(WriteDisposition::Applied(_)) => {}
                Ok(WriteDisposition::Superseded) => return Err(WatchStepError::CustodyLost),
                Err(_) => {
                    first_error.get_or_insert(WatchStepError::Transient(AttemptError::Unavailable));
                    continue;
                }
            }
        }
        if targets[idx].observed_key_ids.is_empty() {
            if !targets[idx].revoked_key_ids.is_empty() {
                targets[idx].status = LateMintTargetStatus::Revoked;
            } else if pre_read_ms >= watch.expires_at_ms {
                targets[idx].status = LateMintTargetStatus::Exhausted;
            }
            continue;
        }
        let mut delete_failed = false;
        for key_id in targets[idx].observed_key_ids.clone() {
            if !is_current() {
                return Err(WatchStepError::CustodyLost);
            }
            match effects.issuer.revoke(&key_id, grant.expose()).await {
                Ok(()) | Err(KeyIssuerError::Refused(404)) => {}
                Err(error) => {
                    let mapped: WatchStepError = issuer_failure(error).into();
                    if matches!(mapped, WatchStepError::CustodyLost) {
                        return Err(WatchStepError::CustodyLost);
                    }
                    first_error.get_or_insert(mapped);
                    delete_failed = true;
                    break;
                }
            }
        }
        if delete_failed {
            continue;
        }
        // Confirm EVERY observed ID absent in raw owner inventory (immune to
        // key rename), then verify no operation-named key remains active.
        let mut still_active = Vec::new();
        let mut confirm_error = false;
        for key_id in targets[idx].observed_key_ids.clone() {
            if !is_current() {
                return Err(WatchStepError::CustodyLost);
            }
            match effects
                .issuer
                .owner_has_active_key(&key_id, grant.expose())
                .await
            {
                Ok(true) => still_active.push(key_id),
                Ok(false) => targets[idx].revoked_key_ids.push(key_id),
                Err(error) => {
                    still_active.push(key_id);
                    confirm_error = true;
                    first_error.get_or_insert(listing_failure(error).into());
                }
            }
        }
        if !confirm_error {
            match effects.issuer.owned_keys(grant.expose()).await {
                Ok(remaining) => {
                    for owned in remaining {
                        if owned.credential_id == targets[idx].mint_op_id {
                            still_active.push(owned.id);
                        }
                    }
                }
                Err(error) => {
                    confirm_error = true;
                    first_error.get_or_insert(listing_failure(error).into());
                }
            }
        }
        still_active.sort();
        still_active.dedup();
        targets[idx].observed_key_ids = still_active;
        targets[idx].revoked_key_ids.sort();
        targets[idx].revoked_key_ids.dedup();
        if targets[idx].observed_key_ids.is_empty() && !confirm_error {
            targets[idx].status = LateMintTargetStatus::Revoked;
        } else {
            first_error.get_or_insert(WatchStepError::Transient(AttemptError::Unavailable));
        }
    }
    Ok(PatrolStep {
        targets,
        pre_read_ms,
        error: first_error,
    })
}

pub(crate) fn patrol_backoff_ms(attempts: u64) -> i64 {
    let seconds = PATROL_BACKOFF_SECONDS[attempts.min(5) as usize];
    i64::try_from(seconds.saturating_mul(1_000)).unwrap_or(600_000)
}
