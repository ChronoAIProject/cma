//! Post-settlement late-key patrol for DirectRevocation Mint debts.
//!
//! When `credential_retirement_receipts=false` (`CredentialSettlement::DirectRevocation`),
//! an unsettled Mint that settles empty after `DIRECT_MINT_QUIESCENCE_MS` (20s)
//! atomically hands off an active `late_mint_watch` on the settled `outbox_debts`
//! row. `OutboxWorker` patrols due watches with atomic claim leases across
//! restarts and replicas on bounded backoff (`[15s, 30s, 60s, 120s, 300s, 600s]`)
//! until either a late key matching `cma:<deployment>:<mint_op_id>` is observed,
//! revoked, and verified absent (preserving all unrelated active keys), or a
//! confirming empty read begins at or after `expires_at_ms` (24h horizon).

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
    AttemptError, LateMintWatchCandidate, LateMintWatchOutcome, OutboxDebtStore, WriteDisposition,
    WriterError, LATE_MINT_WATCH_LEASE_MS,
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

pub(crate) async fn attempt_watch(
    store: &OutboxDebtStore,
    effects: &CredentialEffects,
    watch: &LateMintWatchCandidate,
    member: &str,
    is_current: &(dyn Fn() -> bool + Send + Sync),
    clock: impl Fn() -> i64 + Send + Sync,
    backoff_override_ms: Option<i64>,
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
    let budget = Duration::from_millis(remaining_ms).min(PATROL_EFFECT_TIMEOUT);
    let step = time::timeout(
        budget,
        patrol_targets(store, effects, watch, &claim_current),
    )
    .await
    .unwrap_or(Err(WatchStepError::Transient(AttemptError::Unavailable)));
    if !is_current() {
        return Ok(None);
    }
    let finished = clock();
    let delay_ms = backoff_override_ms.unwrap_or_else(|| patrol_backoff_ms(watch.attempts));
    let (outcome, metric_label) = match step {
        Ok(PatrolResult::Revoked(revoked_keys)) => {
            tracing::warn!(
                debt_key = %watch.debt_key,
                sandbox_id = %watch.sandbox_id,
                revoked_count = revoked_keys.len(),
                "Late-mint patrol discovered and revoked delayed active provider key(s)"
            );
            (LateMintWatchOutcome::Revoked { revoked_keys }, "revoked")
        }
        Ok(PatrolResult::Empty { pre_read_ms }) if pre_read_ms >= watch.expires_at_ms => {
            tracing::info!(
                debt_key = %watch.debt_key,
                sandbox_id = %watch.sandbox_id,
                attempts = watch.attempts + 1,
                "Late-mint patrol horizon reached with confirming empty inventory"
            );
            (LateMintWatchOutcome::Exhausted, "exhausted")
        }
        Ok(PatrolResult::Empty { .. }) => {
            let next_patrol_at_ms = finished
                .saturating_add(delay_ms)
                .min(watch.expires_at_ms)
                .max(finished.saturating_add(1));
            (
                LateMintWatchOutcome::Reschedule {
                    next_patrol_at_ms,
                    last_error: None,
                },
                "empty_rescheduled",
            )
        }
        Err(WatchStepError::GrantUnavailable) => {
            tracing::warn!(
                debt_key = %watch.debt_key,
                sandbox_id = %watch.sandbox_id,
                attempts = watch.attempts + 1,
                "Late-mint patrol retained watch because owner grant is unavailable"
            );
            (
                LateMintWatchOutcome::Reschedule {
                    next_patrol_at_ms: finished
                        .saturating_add(delay_ms)
                        .max(finished.saturating_add(1)),
                    last_error: Some(AttemptError::ReauthorizationRequired),
                },
                "grant_unavailable",
            )
        }
        Err(WatchStepError::Transient(error)) => {
            tracing::warn!(
                debt_key = %watch.debt_key,
                sandbox_id = %watch.sandbox_id,
                attempts = watch.attempts + 1,
                error = ?error,
                "Late-mint patrol retained watch after provider or store failure"
            );
            (
                LateMintWatchOutcome::Reschedule {
                    next_patrol_at_ms: finished
                        .saturating_add(delay_ms)
                        .max(finished.saturating_add(1)),
                    last_error: Some(error),
                },
                "provider_error",
            )
        }
        Err(WatchStepError::CustodyLost) => return Ok(None),
    };
    let committed = store
        .finish_late_mint_watch(&claim, outcome, finished)
        .await?;
    if matches!(committed, WriteDisposition::Applied(_)) {
        metrics::late_mint_watch_completed(metric_label);
    }
    Ok(Some(committed))
}

enum PatrolResult {
    Revoked(Vec<String>),
    Empty { pre_read_ms: i64 },
}

async fn patrol_targets(
    store: &OutboxDebtStore,
    effects: &CredentialEffects,
    watch: &LateMintWatchCandidate,
    is_current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<PatrolResult, WatchStepError> {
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
    let mut revoked_all = Vec::new();
    for target in &watch.targets {
        if target.provider_identity != expected_provider
            || matches!(target.mint_op_id.as_str(), "." | "..")
            || !valid_provider_key_id(&target.mint_op_id)
        {
            return Err(WatchStepError::Transient(AttemptError::AuthorityMismatch));
        }
        let mut matching: Vec<String> = effects
            .issuer
            .owned_keys(grant.expose())
            .await
            .map_err(listing_failure)?
            .into_iter()
            .filter(|owned| owned.credential_id == target.mint_op_id)
            .map(|owned| owned.id)
            .collect();
        matching.sort();
        matching.dedup();
        for key_id in &matching {
            if !is_current() {
                return Err(WatchStepError::CustodyLost);
            }
            match effects.issuer.revoke(key_id, grant.expose()).await {
                Ok(()) | Err(KeyIssuerError::Refused(404)) => {}
                Err(error) => return Err(issuer_failure(error).into()),
            }
        }
        if !is_current() {
            return Err(WatchStepError::CustodyLost);
        }
        if !matching.is_empty() {
            // Confirm BOTH operation-named absence AND exact-key-ID absence.
            let remaining = effects
                .issuer
                .owned_keys(grant.expose())
                .await
                .map_err(listing_failure)?;
            if remaining
                .iter()
                .any(|owned| owned.credential_id == target.mint_op_id)
            {
                return Err(WatchStepError::Transient(AttemptError::Unavailable));
            }
            for key_id in &matching {
                if !is_current() {
                    return Err(WatchStepError::CustodyLost);
                }
                let still_active = effects
                    .issuer
                    .owner_has_active_key(key_id, grant.expose())
                    .await
                    .map_err(listing_failure)?;
                if still_active {
                    return Err(WatchStepError::Transient(AttemptError::Unavailable));
                }
            }
            revoked_all.extend(matching);
        }
    }
    if revoked_all.is_empty() {
        Ok(PatrolResult::Empty { pre_read_ms })
    } else {
        Ok(PatrolResult::Revoked(revoked_all))
    }
}

pub(crate) fn patrol_backoff_ms(attempts: u64) -> i64 {
    let seconds = PATROL_BACKOFF_SECONDS[attempts.min(5) as usize];
    i64::try_from(seconds.saturating_mul(1_000)).unwrap_or(600_000)
}
