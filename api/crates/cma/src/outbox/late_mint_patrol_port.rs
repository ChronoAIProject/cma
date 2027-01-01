//! Bind the Sandbox Ops patrol to the original outbox and issuer ports.

use cma_auth::{
    auth::keys::{KeyIssuerError, OwnedKey},
    SecretValue,
};
use cma_sandbox_ops::{
    outbox_credential_rules::{credential_delete_replay, credential_quiesce_at},
    outbox_late_mint::{
        self, LateMintPassPort, LateMintPatrolPort, PatrolWatch, WatchDiagnostic, WatchOutcome,
        WatchStepError, PATROL_EFFECT_TIMEOUT,
    },
    outbox_late_mint_rules::patrol_credential_failure,
    outbox_metrics,
    outbox_pass::CurrentBucket,
};
use layer2_core::SubjectId;

pub(crate) use cma_sandbox_ops::outbox_late_mint::PatrolTuning;

use super::{
    credential::{issuer_failure, listing_failure, CredentialSettlement},
    worker::{CredentialEffects, OutboxDependencies},
};
use crate::store::outbox_debts::{
    AttemptError, LateMintWatchCandidate, LateMintWatchClaim, LateMintWatchOutcome,
    LateMintWatchTargetState, OutboxDebtStore, WriteDisposition, WriterError,
    LATE_MINT_WATCH_LEASE_MS,
};

// formal: core — Forward the selected worker scope to the patrol pass. | cma_sandbox_ops::outbox_late_mint_rules::patrol_direct_effects
pub(super) async fn run_pass(
    deps: &OutboxDependencies,
    buckets: &[u16],
    member: &str,
    bucket_is_current: &CurrentBucket<'_>,
    clock: fn() -> i64,
) -> Result<(), WriterError> {
    outbox_late_mint::run_pass(
        &PassPort { deps, clock },
        buckets,
        member,
        bucket_is_current,
    )
    .await
}

struct PassPort<'a> {
    deps: &'a OutboxDependencies,
    clock: fn() -> i64,
}

#[async_trait::async_trait]
impl LateMintPassPort for PassPort<'_> {
    type Candidate = LateMintWatchCandidate;
    type Effects = CredentialEffects;
    type Error = WriterError;

    // formal: no decision — Borrow the same configured effects and retain their actual settlement tag.
    fn credential_effects(&self) -> Option<(CredentialSettlement, &Self::Effects)> {
        self.deps
            .credentials
            .as_ref()
            .map(|effects| (effects.settlement, effects))
    }

    // formal: no decision — Sample the original pass clock.
    fn now(&self) -> i64 {
        (self.clock)()
    }

    // formal: no decision — Forward the exact scope, sample and page limit to the existing store.
    async fn due_watches(
        &self,
        buckets: &[u16],
        at: i64,
        limit: u16,
    ) -> Result<Vec<LateMintWatchCandidate>, WriterError> {
        self.deps
            .store
            .due_late_mint_watches_in(buckets, at, limit)
            .await
    }

    // formal: no decision — Bind the actual candidate, its shard observation and original member.
    async fn attempt(
        &self,
        watch: &LateMintWatchCandidate,
        effects: &CredentialEffects,
        member: &str,
        current: &CurrentBucket<'_>,
    ) -> Result<(), WriterError> {
        let is_current = || current(watch.shard_id);
        attempt_watch(
            &self.deps.store,
            effects,
            watch,
            member,
            &is_current,
            self.clock,
            None,
        )
        .await?;
        Ok(())
    }

    // formal: blocked — Record the deferred watch and the original store error with tracing. | late_mint_patrol::patrol_pass_only_reads_direct_watches
    fn deferred(&self, watch: &LateMintWatchCandidate, error: &WriterError) {
        tracing::warn!(
            debt_key = %watch.debt_key,
            error = %error,
            "Late-mint patrol watch update failed and remains recoverable"
        );
    }
}

// formal: no decision — Supply the original production timeout and caller's optional backoff.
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

// formal: no decision — Forward the concrete candidate and existing ports to Sandbox Ops.
pub(crate) async fn attempt_watch_with_tuning(
    store: &OutboxDebtStore,
    effects: &CredentialEffects,
    watch: &LateMintWatchCandidate,
    member: &str,
    is_current: &(dyn Fn() -> bool + Send + Sync),
    clock: impl Fn() -> i64 + Send + Sync,
    tuning: PatrolTuning,
) -> Result<Option<WriteDisposition>, WriterError> {
    let port = PatrolPort {
        store,
        effects,
        watch,
        member,
        is_current,
        clock: &clock,
    };
    outbox_late_mint::attempt_watch(
        &port,
        PatrolWatch {
            owner: &watch.owner_id,
            targets: &watch.targets,
            attempts: watch.attempts,
            expires_at_ms: watch.expires_at_ms,
        },
        tuning,
    )
    .await
}

struct PatrolPort<'a> {
    store: &'a OutboxDebtStore,
    effects: &'a CredentialEffects,
    watch: &'a LateMintWatchCandidate,
    member: &'a str,
    is_current: &'a (dyn Fn() -> bool + Send + Sync),
    clock: &'a (dyn Fn() -> i64 + Send + Sync),
}

#[async_trait::async_trait]
impl LateMintPatrolPort for PatrolPort<'_> {
    type Claim = LateMintWatchClaim;
    type Error = WriterError;
    type Disposition = WriteDisposition;
    type Fault = AttemptError;

    // formal: no decision — Read the same shard observation.
    fn current(&self) -> bool {
        (self.is_current)()
    }

    // formal: no decision — Sample the same patrol clock.
    fn now(&self) -> i64 {
        (self.clock)()
    }

    // formal: no decision — Read the identity of the configured key issuer.
    fn provider_identity(&self) -> String {
        self.effects.issuer.provider_identity()
    }

    // formal: blocked — Record the selected diagnostic with the original watch identifiers. | late_mint_patrol::patrol_keeps_the_checkpoint_before_deletion
    fn report(&self, diagnostic: WatchDiagnostic, fault: Option<AttemptError>) {
        match diagnostic {
            WatchDiagnostic::Exhausted => tracing::info!(
                debt_key = %self.watch.debt_key,
                sandbox_id = %self.watch.sandbox_id,
                attempts = self.watch.attempts + 1,
                "Late-mint patrol horizon reached with confirming empty inventory"
            ),
            WatchDiagnostic::Revoked(revoked_count) => tracing::warn!(
                debt_key = %self.watch.debt_key,
                sandbox_id = %self.watch.sandbox_id,
                revoked_count,
                "Late-mint patrol closed watch after revoking delayed provider key(s)"
            ),
            WatchDiagnostic::GrantUnavailable => tracing::warn!(
                debt_key = %self.watch.debt_key,
                sandbox_id = %self.watch.sandbox_id,
                attempts = self.watch.attempts + 1,
                error = ?fault.expect("grant unavailable carries an attempt error"),
                "Late-mint patrol retained watch because owner grant is unavailable"
            ),
            WatchDiagnostic::ProviderError => tracing::warn!(
                debt_key = %self.watch.debt_key,
                sandbox_id = %self.watch.sandbox_id,
                attempts = self.watch.attempts + 1,
                error = ?fault.expect("provider error carries an attempt error"),
                "Late-mint patrol retained watch after provider or store failure"
            ),
        }
    }

    // formal: no decision — Record the already selected publication label.
    fn metric(&self, label: &'static str) {
        outbox_metrics::late_mint_watch_completed(label);
    }

    // formal: core — Bind the original row and member, using the proved saturating lease time. | cma_sandbox_ops::outbox_credential_rules::credential_quiesce_at
    async fn claim(&self, started: i64) -> Result<Option<(Self::Claim, i64)>, Self::Error> {
        let deadline = credential_quiesce_at(started, LATE_MINT_WATCH_LEASE_MS);
        self.store
            .claim_late_mint_watch(self.watch, self.member, started, deadline)
            .await
            .map(|claimed| {
                claimed.map(|claim| {
                    let lease_until = claim.lease_until_ms;
                    (claim, lease_until)
                })
            })
    }

    // formal: no decision — Sample the same store server clock before inventory.
    async fn server_time_ms(&self) -> Result<i64, Self::Error> {
        self.store.server_time_ms().await
    }

    // formal: no decision — Read the original owner token and preserve the unavailable category.
    async fn token(
        &self,
        owner: &SubjectId,
    ) -> Result<Option<SecretValue>, WatchStepError<AttemptError>> {
        self.effects
            .grants
            .token_for(owner)
            .await
            .map_err(|_| WatchStepError::Transient(AttemptError::Unavailable))
    }

    // formal: no decision — Read the same issuer inventory and project the original listing error.
    async fn list(
        &self,
        grant: &SecretValue,
    ) -> Result<Vec<OwnedKey>, WatchStepError<AttemptError>> {
        self.effects
            .issuer
            .owned_keys(grant.expose())
            .await
            .map_err(|error| patrol_credential_failure(listing_failure(error)))
    }

    // formal: no decision — Checkpoint the actual selected target list under the original live claim.
    async fn persist_keys(
        &self,
        claim: &Self::Claim,
        targets: &[LateMintWatchTargetState],
    ) -> Result<bool, Self::Error> {
        self.store
            .persist_late_mint_observed_keys(claim, targets, self.now())
            .await
            .map(|write| matches!(write, WriteDisposition::Applied(_)))
    }

    // formal: core — Use the existing exact-delete replay rule for the issuer's actual status. | cma_sandbox_ops::outbox_credential_rules::credential_delete_replay
    async fn revoke(
        &self,
        key: &str,
        grant: &SecretValue,
    ) -> Result<(), WatchStepError<AttemptError>> {
        match self.effects.issuer.revoke(key, grant.expose()).await {
            Ok(()) => Ok(()),
            Err(KeyIssuerError::Refused(status)) if credential_delete_replay(status, false) => {
                Ok(())
            }
            Err(error) => Err(patrol_credential_failure(issuer_failure(error))),
        }
    }

    // formal: no decision — Read the exact key in the raw owner inventory.
    async fn key_active(
        &self,
        key: &str,
        grant: &SecretValue,
    ) -> Result<bool, WatchStepError<AttemptError>> {
        self.effects
            .issuer
            .owner_has_active_key(key, grant.expose())
            .await
            .map_err(|error| patrol_credential_failure(listing_failure(error)))
    }

    // formal: no decision — Forward the selected result, including whether stored targets are replaced.
    async fn finish(
        &self,
        claim: &Self::Claim,
        outcome: WatchOutcome<AttemptError>,
        finished: i64,
    ) -> Result<(Self::Disposition, bool), Self::Error> {
        let outcome = match outcome {
            WatchOutcome::Revoked {
                targets,
                revoked_keys,
            } => LateMintWatchOutcome::Revoked {
                targets,
                revoked_keys,
            },
            WatchOutcome::Exhausted { targets } => LateMintWatchOutcome::Exhausted { targets },
            WatchOutcome::Reschedule {
                targets,
                next_patrol_at_ms,
                last_error,
            } => LateMintWatchOutcome::Reschedule {
                targets,
                next_patrol_at_ms,
                last_error,
            },
        };
        self.store
            .finish_late_mint_watch(claim, outcome, finished)
            .await
            .map(|write| {
                let applied = matches!(write, WriteDisposition::Applied(_));
                (write, applied)
            })
    }

    // formal: no decision — Use the existing store or transport error.
    fn unavailable(&self) -> AttemptError {
        AttemptError::Unavailable
    }

    // formal: no decision — Use the existing target identity refusal.
    fn authority_mismatch(&self) -> AttemptError {
        AttemptError::AuthorityMismatch
    }

    // formal: no decision — Use the existing grant refusal.
    fn reauthorization(&self) -> AttemptError {
        AttemptError::ReauthorizationRequired
    }
}

// formal: core — Reuse the original fixed delay for the actual attempt count. | cma_sandbox_ops::outbox_credential_rules::credential_watch_backoff
#[cfg(test)]
pub(crate) fn patrol_backoff_ms(attempts: u64) -> i64 {
    cma_sandbox_ops::outbox_credential_rules::credential_watch_backoff(attempts)
}
