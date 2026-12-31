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

use cma_auth::{auth::keys::OwnedKey, SecretValue};
use layer2_core::SubjectId;
use tokio::time;

use crate::outbox_late_mint_rules::{
    late_mint_budget, late_mint_closure, late_mint_delay, late_mint_publication,
    patrol_confirmed_revocation, patrol_direct_effects, patrol_fault, patrol_inventory_keys,
    patrol_keys_changed, patrol_normalized_keys, patrol_observed_target, patrol_target_admission,
    CredentialSettlement, ObservedPatrolTarget, PatrolBudget, PatrolProgress, PatrolPublication,
    PatrolTargetAdmission,
};
use crate::outbox_late_mint_state::{LateMintTargetStatus, LateMintWatchTargetState};
use crate::outbox_pass::{dispatch_due_candidates, CurrentBucket, CLAIM_LIMIT};
use crate::outbox_rules::outbox_claim_live;

pub const PATROL_EFFECT_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Clone, Copy)]
pub struct PatrolTuning {
    pub backoff_override_ms: Option<i64>,
    pub effect_timeout: Duration,
}

pub struct PatrolWatch<'a> {
    pub owner: &'a SubjectId,
    pub targets: &'a [LateMintWatchTargetState],
    pub expires_at_ms: i64,
    pub attempts: u64,
}

pub enum WatchOutcome<E> {
    Revoked {
        targets: Vec<LateMintWatchTargetState>,
        revoked_keys: Vec<String>,
    },
    Reschedule {
        targets: Option<Vec<LateMintWatchTargetState>>,
        next_patrol_at_ms: i64,
        last_error: Option<E>,
    },
    Exhausted {
        targets: Vec<LateMintWatchTargetState>,
    },
}

pub enum WatchDiagnostic {
    Exhausted,
    Revoked(usize),
    GrantUnavailable,
    ProviderError,
}

#[async_trait::async_trait]
pub trait LateMintPassPort: Sync {
    type Candidate: Send + Sync;
    type Effects: Sync;
    type Error: Send;

    fn credential_effects(&self) -> Option<(CredentialSettlement, &Self::Effects)>;
    fn now(&self) -> i64;
    async fn due_watches(
        &self,
        buckets: &[u16],
        at: i64,
        limit: u16,
    ) -> Result<Vec<Self::Candidate>, Self::Error>;
    async fn attempt(
        &self,
        candidate: &Self::Candidate,
        effects: &Self::Effects,
        member: &str,
        current: &CurrentBucket<'_>,
    ) -> Result<(), Self::Error>;
    fn deferred(&self, candidate: &Self::Candidate, error: &Self::Error);
}

// formal: blocked — Await the due page and bounded concurrent attempts after patrol_direct_effects admits the configured settlement. | late_mint_patrol::patrol_pass_only_reads_direct_watches
pub async fn run_pass<P: LateMintPassPort>(
    port: &P,
    buckets: &[u16],
    member: &str,
    current: &CurrentBucket<'_>,
) -> Result<(), P::Error> {
    let Some(effects) = patrol_direct_effects(port.credential_effects()) else {
        return Ok(());
    };
    let watches = port.due_watches(buckets, port.now(), CLAIM_LIMIT).await?;
    dispatch_due_candidates(watches, |watch| async move {
        if let Err(error) = port.attempt(&watch, effects, member, current).await {
            port.deferred(&watch, &error);
        }
    })
    .await;
    Ok(())
}

#[async_trait::async_trait]
pub trait LateMintPatrolPort: Sync {
    type Claim: Send + Sync;
    type Error: Send;
    type Disposition: Send;
    type Fault: Copy + Send;

    fn current(&self) -> bool;
    fn now(&self) -> i64;
    fn provider_identity(&self) -> String;
    fn report(&self, diagnostic: WatchDiagnostic, fault: Option<Self::Fault>);
    fn metric(&self, label: &'static str);

    async fn claim(&self, started: i64) -> Result<Option<(Self::Claim, i64)>, Self::Error>;
    async fn server_time_ms(&self) -> Result<i64, Self::Error>;
    async fn token(
        &self,
        owner: &SubjectId,
    ) -> Result<Option<SecretValue>, WatchStepError<Self::Fault>>;
    async fn list(&self, grant: &SecretValue)
        -> Result<Vec<OwnedKey>, WatchStepError<Self::Fault>>;
    async fn persist_keys(
        &self,
        claim: &Self::Claim,
        targets: &[LateMintWatchTargetState],
    ) -> Result<bool, Self::Error>;
    async fn revoke(
        &self,
        key: &str,
        grant: &SecretValue,
    ) -> Result<(), WatchStepError<Self::Fault>>;
    async fn key_active(
        &self,
        key: &str,
        grant: &SecretValue,
    ) -> Result<bool, WatchStepError<Self::Fault>>;
    async fn finish(
        &self,
        claim: &Self::Claim,
        outcome: WatchOutcome<Self::Fault>,
        finished: i64,
    ) -> Result<(Self::Disposition, bool), Self::Error>;

    fn unavailable(&self) -> Self::Fault;
    fn authority_mismatch(&self) -> Self::Fault;
    fn reauthorization(&self) -> Self::Fault;
}

pub use crate::outbox_late_mint_rules::WatchStepError;

// formal: blocked — Tokio bounds the existing claim and effect futures. The patrol rules select the lease, exact timeout, backoff and publication. | late_mint_patrol::patrol_keeps_the_checkpoint_before_deletion
pub async fn attempt_watch<P: LateMintPatrolPort>(
    port: &P,
    watch: PatrolWatch<'_>,
    tuning: PatrolTuning,
) -> Result<Option<P::Disposition>, P::Error> {
    if !port.current() {
        return Ok(None);
    }
    let started = port.now();
    let Some((claim, lease_until)) = port.claim(started).await? else {
        return Ok(None);
    };
    if !port.current() || !outbox_claim_live(port.now(), lease_until) {
        return Ok(None);
    }
    let claim_current = || port.current() && outbox_claim_live(port.now(), lease_until);
    let budget = match late_mint_budget(port.now(), lease_until, tuning.effect_timeout.as_nanos()) {
        PatrolBudget::Configured => tuning.effect_timeout,
        PatrolBudget::LeaseMillis(ms) => Duration::from_millis(ms),
    };
    let step = time::timeout(budget, patrol_targets(port, &watch, &claim, &claim_current))
        .await
        .unwrap_or(Err(WatchStepError::Transient(port.unavailable())));
    if !port.current() {
        return Ok(None);
    }
    let finished = port.now();
    let delay = late_mint_delay(tuning.backoff_override_ms, watch.attempts);
    let (targets, progress, fault) = match step {
        Ok(PatrolStep {
            targets,
            error: None,
            pre_read_ms,
        }) => {
            let closure = late_mint_closure(&targets);
            (
                Some(targets),
                PatrolProgress::Scanned {
                    closure,
                    pre_read: pre_read_ms,
                },
                None,
            )
        }
        Ok(PatrolStep {
            targets,
            error: Some(reason),
            ..
        }) => {
            let (progress, fault) = patrol_fault(reason, port.reauthorization());
            (Some(targets), progress, fault)
        }
        Err(reason) => {
            let (progress, fault) = patrol_fault(reason, port.reauthorization());
            (None, progress, fault)
        }
    };
    let (outcome, label, finish_at) =
        match late_mint_publication(progress, finished, delay, watch.expires_at_ms) {
            PatrolPublication::Exhausted { at } => {
                port.report(WatchDiagnostic::Exhausted, None);
                (
                    WatchOutcome::Exhausted {
                        targets: targets.expect("scanned targets"),
                    },
                    "exhausted",
                    at,
                )
            }
            PatrolPublication::Revoked { at } => {
                let targets = targets.expect("scanned targets");
                let revoked_keys = collect_revoked_keys(&targets);
                port.report(WatchDiagnostic::Revoked(revoked_keys.len()), None);
                (
                    WatchOutcome::Revoked {
                        targets,
                        revoked_keys,
                    },
                    "revoked",
                    at,
                )
            }
            PatrolPublication::RescheduleEmpty { due } => (
                WatchOutcome::Reschedule {
                    targets,
                    next_patrol_at_ms: due,
                    last_error: None,
                },
                "empty_rescheduled",
                finished,
            ),
            PatrolPublication::RescheduleGrant { due } => {
                port.report(WatchDiagnostic::GrantUnavailable, fault);
                (
                    WatchOutcome::Reschedule {
                        targets,
                        next_patrol_at_ms: due,
                        last_error: fault,
                    },
                    "grant_unavailable",
                    finished,
                )
            }
            PatrolPublication::RescheduleFailure { due } => {
                port.report(WatchDiagnostic::ProviderError, fault);
                (
                    WatchOutcome::Reschedule {
                        targets,
                        next_patrol_at_ms: due,
                        last_error: fault,
                    },
                    "provider_error",
                    finished,
                )
            }
            PatrolPublication::Hold => return Ok(None),
        };
    let (committed, applied) = port.finish(&claim, outcome, finish_at).await?;
    if applied {
        port.metric(label);
    }
    Ok(Some(committed))
}
// formal: core — Pass every original revoked ID across all targets to the proved normalization. | outbox_late_mint_rules::patrol_normalized_keys
fn collect_revoked_keys(targets: &[LateMintWatchTargetState]) -> Vec<String> {
    let entries = targets
        .iter()
        .flat_map(|target| target.revoked_key_ids.iter());
    normalize_patrol_keys(entries)
}

// formal: core — Borrow every input key for the proved normalization and return the selected strings owned. | outbox_late_mint_rules::patrol_normalized_keys
fn normalize_patrol_keys<'a>(keys: impl Iterator<Item = &'a String>) -> Vec<String> {
    let rows = keys.map(|key| (key.as_str(), ())).collect();
    patrol_normalized_keys(rows)
        .into_iter()
        .map(str::to_owned)
        .collect()
}

struct PatrolStep<E> {
    targets: Vec<LateMintWatchTargetState>,
    pre_read_ms: i64,
    error: Option<WatchStepError<E>>,
}

// formal: blocked — Await the original clock, token, inventory, checkpoint and issuer calls. The patrol rules qualify the target, select original inventory keys, require a changed checkpoint and select terminal target state. | late_mint_patrol::patrol_keeps_the_checkpoint_before_deletion
async fn patrol_targets<P: LateMintPatrolPort>(
    port: &P,
    watch: &PatrolWatch<'_>,
    claim: &P::Claim,
    is_current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<PatrolStep<P::Fault>, WatchStepError<P::Fault>> {
    if !is_current() {
        return Err(WatchStepError::CustodyLost);
    }
    // Sample server time BEFORE reading inventory so horizon exhaustion only
    // triggers when the confirming empty read BEGAN at or after `expires_at_ms`.
    let pre_read_ms = port
        .server_time_ms()
        .await
        .map_err(|_| WatchStepError::Transient(port.unavailable()))?;
    if !is_current() {
        return Err(WatchStepError::CustodyLost);
    }
    let grant = port
        .token(watch.owner)
        .await?
        .ok_or(WatchStepError::GrantUnavailable)?;
    if !is_current() {
        return Err(WatchStepError::CustodyLost);
    }
    let expected_provider = port.provider_identity();
    let mut targets = watch.targets.to_vec();
    let mut first_error: Option<WatchStepError<P::Fault>> = None;

    for idx in 0..targets.len() {
        match patrol_target_admission(
            targets[idx].status,
            &targets[idx].provider_identity,
            &expected_provider,
            &targets[idx].mint_op_id,
        ) {
            PatrolTargetAdmission::Skip => continue,
            PatrolTargetAdmission::Refuse => {
                first_error.get_or_insert(WatchStepError::Transient(port.authority_mismatch()));
                continue;
            }
            PatrolTargetAdmission::Inspect => {}
        }
        let discovered = match port.list(&grant).await {
            Ok(keys) => inventory_for_mint(&keys, &targets[idx].mint_op_id),
            Err(error) => {
                first_error.get_or_insert(error);
                continue;
            }
        };
        let merged = normalize_patrol_keys(targets[idx].observed_key_ids.iter().chain(&discovered));
        if patrol_keys_changed(&targets[idx].observed_key_ids, &merged) {
            targets[idx].observed_key_ids = merged;
            // Durably persist observed exact key IDs BEFORE the first DELETE so
            // restart or key rename cannot lose exact keys.
            match port.persist_keys(claim, &targets).await {
                Ok(true) => {}
                Ok(false) => return Err(WatchStepError::CustodyLost),
                Err(_) => {
                    first_error.get_or_insert(WatchStepError::Transient(port.unavailable()));
                    continue;
                }
            }
        }
        match patrol_observed_target(
            targets[idx].observed_key_ids.len(),
            targets[idx].revoked_key_ids.len(),
            pre_read_ms,
            watch.expires_at_ms,
        ) {
            ObservedPatrolTarget::Revoke => {}
            ObservedPatrolTarget::Open => continue,
            ObservedPatrolTarget::Revoked => {
                targets[idx].status = LateMintTargetStatus::Revoked;
                continue;
            }
            ObservedPatrolTarget::Exhausted => {
                targets[idx].status = LateMintTargetStatus::Exhausted;
                continue;
            }
        }
        let mut delete_failed = false;
        for key_id in targets[idx].observed_key_ids.clone() {
            if !is_current() {
                return Err(WatchStepError::CustodyLost);
            }
            match port.revoke(&key_id, &grant).await {
                Ok(()) => {}
                Err(error) => {
                    if matches!(error, WatchStepError::CustodyLost) {
                        return Err(WatchStepError::CustodyLost);
                    }
                    first_error.get_or_insert(error);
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
            match port.key_active(&key_id, &grant).await {
                Ok(true) => still_active.push(key_id),
                Ok(false) => targets[idx].revoked_key_ids.push(key_id),
                Err(error) => {
                    still_active.push(key_id);
                    confirm_error = true;
                    first_error.get_or_insert(error);
                }
            }
        }
        if !confirm_error {
            match port.list(&grant).await {
                Ok(remaining) => {
                    still_active.extend(inventory_for_mint(&remaining, &targets[idx].mint_op_id));
                }
                Err(error) => {
                    confirm_error = true;
                    first_error.get_or_insert(error);
                }
            }
        }
        targets[idx].observed_key_ids = normalize_patrol_keys(still_active.iter());
        targets[idx].revoked_key_ids = normalize_patrol_keys(targets[idx].revoked_key_ids.iter());
        if patrol_confirmed_revocation(targets[idx].observed_key_ids.len(), confirm_error) {
            targets[idx].status = LateMintTargetStatus::Revoked;
        } else {
            first_error.get_or_insert(WatchStepError::Transient(port.unavailable()));
        }
    }
    Ok(PatrolStep {
        targets,
        pre_read_ms,
        error: first_error,
    })
}

// formal: core — Project each original inventory row, then retain the keys selected by the proved rule. | outbox_late_mint_rules::patrol_inventory_keys
fn inventory_for_mint(inventory: &[OwnedKey], mint: &str) -> Vec<String> {
    let rows: Vec<_> = inventory
        .iter()
        .map(|row| (row.credential_id.as_str(), row.id.as_str()))
        .collect();
    patrol_inventory_keys(&rows, mint)
        .into_iter()
        .map(str::to_owned)
        .collect()
}
