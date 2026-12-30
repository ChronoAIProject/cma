//! Direct revocation settles only from the owner's complete active key
//! inventory. When an unsettled mint sees an empty listing before the
//! in-flight mint lease can have quiesced, retirement defers instead of
//! settling early so a delayed provider commit cannot leak an active key.

use super::{CredentialFailure, CredentialRetirement};
use crate::{
    auth::persistence::SecretValue,
    store::outbox_debts::{
        AttemptError, CredentialTarget, LateMintWatchTarget, SealedCredentialAuthority,
    },
};
use cma_am_auth::auth::keys::{
    valid_provider_key_id, KeyIssuerError, OwnedKey, ProviderKeyListingError,
};
use cma_sandbox_ops::{
    outbox_credential_rules::{
        credential_delete_replay, credential_http_refusal, credential_mint_listing, HttpRefusal,
        MintListingDecision,
    },
    rules::history_digest_valid,
};
use layer2_core::SubjectId;

/// The issuer's credential identifier bound, which names minted keys.
const MAX_CREDENTIAL_ID_BYTES: usize = 128;

/// Minimum quiescence window after mint dispatch / pending-debt activation
/// before an empty direct listing may settle an unsettled
/// `CredentialTarget::Mint` as absent.
///
/// Residual-window contract: when `credential_retirement_receipts=false`
/// (`CredentialSettlement::DirectRevocation`), the issuer exposes only key
/// creation, owner inventory listing, and key deletion — with no mint-request
/// lookup, caller idempotency key, or provider-enforced commit deadline.
/// `DIRECT_MINT_QUIESCENCE_MS` (20s) bounds the 15s `WorkAuthority`
/// (`WORK_LEASE_SECONDS`) mint lease plus provider commit skew by ensuring the
/// confirming empty inventory read BEGINS at or after `anchor + 20s` (anchored
/// to dispatch/pending-activation, never Create admission).
///
/// Residual exposure & retention: when an unsettled DirectRevocation Mint
/// settles empty after `DIRECT_MINT_QUIESCENCE_MS`, the atomic settlement write
/// also persists an active `late_mint_watch` on the settled `outbox_debts` row
/// so `OutboxWorker` continues patrolling on bounded backoff (15s -> 10m cap)
/// across restarts up to `LATE_MINT_WATCH_HORIZON_MS` (24h). Residual exposure
/// remains only if a provider commit lands after the 24h patrol horizon (or
/// after account erasure deletes settled rows whose parents are purged in
/// `store/account_erasure/guards.rs`) and the minting producer was lost before
/// receiving the reply. Historical reconciliation of prior empty settlements
/// predating this handoff is tracked separately; exact issuer-tombstone
/// finality requires `credential_retirement_receipts=true`
/// (`CredentialSettlement::Receipts`).
pub(crate) const DIRECT_MINT_QUIESCENCE_MS: i64 = 20_000;

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum DirectDisposition {
    Revoked,
    Absent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QuiescenceSchedule {
    pub quiescence_ms: i64,
    pub watch_initial_delay_ms: i64,
    pub watch_horizon_ms: i64,
}

impl Default for QuiescenceSchedule {
    fn default() -> Self {
        Self {
            quiescence_ms: DIRECT_MINT_QUIESCENCE_MS,
            watch_initial_delay_ms: crate::store::outbox_debts::LATE_MINT_WATCH_INITIAL_DELAY_MS,
            watch_horizon_ms: crate::store::outbox_debts::LATE_MINT_WATCH_HORIZON_MS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MintQuiescence {
    pub anchor_ms: Option<i64>,
    pub window_ms: i64,
}

pub(super) enum DirectOutcome {
    Proof {
        bytes: Vec<u8>,
        watch: Option<LateMintWatchTarget>,
    },
    Defer {
        next_attempt_at_ms: i64,
        anchor_ms: Option<i64>,
    },
}

/// Only skip Mint quiescence when durable `credential_issuance_authority`
/// proves that a sibling `CredentialTarget::Key` in this exact debt was issued
/// by this exact `(mint_op_id, provider_identity, request_digest)` operation.
pub(super) fn has_linked_issued_key(
    authority: Option<&SealedCredentialAuthority>,
    targets: &[CredentialTarget],
    mint: &CredentialTarget,
) -> bool {
    let CredentialTarget::Mint {
        mint_op_id,
        provider_identity,
        request_digest,
    } = mint
    else {
        return false;
    };
    let Some(authority) = authority else {
        return false;
    };
    let Some(mint_issuance) = authority.targets.iter().find_map(|entry| {
        (entry.target == *mint)
            .then_some(entry.issuance.as_ref())
            .flatten()
            .filter(|issuance| {
                issuance.mint_op_id == *mint_op_id && issuance.request_digest == *request_digest
            })
    }) else {
        return false;
    };
    authority.targets.iter().any(|entry| {
        matches!(
            &entry.target,
            CredentialTarget::Key {
                provider_identity: key_provider,
                ..
            } if key_provider == provider_identity
        ) && entry.issuance.as_ref() == Some(mint_issuance)
            && targets.contains(&entry.target)
    })
}

#[async_trait::async_trait]
pub(super) trait QuiescenceClock: Send + Sync {
    async fn server_time_ms(&self) -> Result<i64, CredentialFailure>;
}

#[async_trait::async_trait]
impl QuiescenceClock for crate::store::outbox_debts::OutboxDebtStore {
    async fn server_time_ms(&self) -> Result<i64, CredentialFailure> {
        crate::store::outbox_debts::OutboxDebtStore::server_time_ms(self)
            .await
            .map_err(|_| CredentialFailure::Retry(AttemptError::Unavailable))
    }
}

#[cfg(test)]
pub(super) struct NoQuiescenceClock;

#[cfg(test)]
#[async_trait::async_trait]
impl QuiescenceClock for NoQuiescenceClock {
    async fn server_time_ms(&self) -> Result<i64, CredentialFailure> {
        Ok(i64::MAX)
    }
}

pub(super) type AttemptRevocations =
    std::collections::BTreeMap<(String, String), DirectDisposition>;

pub(super) struct DirectContext<'a> {
    pub owner: &'a SubjectId,
    pub provider_identity: &'a str,
    pub target: &'a CredentialTarget,
    pub grant: &'a SecretValue,
    pub mint_quiescence: Option<MintQuiescence>,
}

impl CredentialRetirement<'_> {
    /// Revoke the exact issued keys under the owner's grant, then prove from
    /// the owner's complete active key listing that none remains.
    pub(super) async fn revoke_directly(
        &self,
        context: DirectContext<'_>,
        attempt_revoked: &mut AttemptRevocations,
        clock: &dyn QuiescenceClock,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<DirectOutcome, CredentialFailure> {
        use CredentialFailure::{CustodyLost, Permanent};

        let DirectContext {
            owner,
            provider_identity,
            target,
            grant,
            mint_quiescence,
        } = context;
        let proof = match target {
            CredentialTarget::Mint {
                mint_op_id,
                request_digest,
                ..
            } => {
                // The issuer names a minted key `cma:{deployment}:{operation}`,
                // so only a valid credential identifier can name one.
                if matches!(mint_op_id.as_str(), "." | "..")
                    || mint_op_id.len() > MAX_CREDENTIAL_ID_BYTES
                    || !valid_provider_key_id(mint_op_id)
                {
                    return Err(Permanent(AttemptError::InvalidPayload));
                }
                // Sample server time BEFORE reading inventory so an empty
                // listing can only settle when the read began at or after quiescence.
                let pre_read_ms = match mint_quiescence {
                    Some(_) => {
                        let now_ms = clock.server_time_ms().await?;
                        if !is_current() {
                            return Err(CustodyLost);
                        }
                        Some(now_ms)
                    }
                    None => None,
                };
                let revoked = self
                    .revoke_issued(
                        provider_identity,
                        mint_op_id,
                        grant,
                        attempt_revoked,
                        is_current,
                    )
                    .await?;
                let watch = match credential_mint_listing(
                    revoked.len(),
                    mint_quiescence.map(|q| (q.anchor_ms, q.window_ms)),
                    pre_read_ms,
                ) {
                    MintListingDecision::Settle => None,
                    MintListingDecision::Watch => Some(LateMintWatchTarget {
                        mint_op_id: mint_op_id.clone(),
                        provider_identity: provider_identity.to_owned(),
                        request_digest: request_digest.clone(),
                    }),
                    MintListingDecision::Defer { due, anchor } => {
                        return Ok(DirectOutcome::Defer {
                            next_attempt_at_ms: due,
                            anchor_ms: anchor,
                        });
                    }
                };
                (
                    serde_json::to_vec(&(
                        "direct_revocation",
                        provider_identity,
                        owner,
                        mint_op_id,
                        request_digest,
                        revoked,
                    )),
                    watch,
                )
            }
            CredentialTarget::Key {
                provider_key_id, ..
            } => {
                let disposition = self
                    .revoke_key(
                        provider_identity,
                        provider_key_id,
                        grant,
                        attempt_revoked,
                        is_current,
                    )
                    .await?;
                (
                    serde_json::to_vec(&(
                        "direct_revocation",
                        provider_identity,
                        owner,
                        provider_key_id,
                        disposition,
                    )),
                    None,
                )
            }
        };
        proof
            .0
            .map(|bytes| DirectOutcome::Proof {
                bytes,
                watch: proof.1,
            })
            .map_err(|_| Permanent(AttemptError::InvalidPayload))
    }

    /// Delete every active key the original mint issued. A key that is already
    /// gone answers 404; the final listing decides.
    async fn revoke_issued(
        &self,
        provider_identity: &str,
        operation: &str,
        grant: &SecretValue,
        attempt_revoked: &mut AttemptRevocations,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Vec<String>, CredentialFailure> {
        use CredentialFailure::{CustodyLost, Retry};

        let issued = self.issued_by(operation, grant).await?;
        for key in &issued {
            if !is_current() {
                return Err(CustodyLost);
            }
            let dedup_key = (provider_identity.to_owned(), key.clone());
            if attempt_revoked.contains_key(&dedup_key) {
                continue;
            }
            let disposition = match self.issuer.revoke(key, grant.expose()).await {
                Ok(()) => DirectDisposition::Revoked,
                Err(KeyIssuerError::Refused(status)) if credential_delete_replay(status, false) => {
                    DirectDisposition::Absent
                }
                Err(error) => return Err(issuer_failure(error)),
            };
            attempt_revoked.insert(dedup_key, disposition);
        }
        if !is_current() {
            return Err(CustodyLost);
        }
        if !self.issued_by(operation, grant).await?.is_empty() {
            return Err(Retry(AttemptError::Unavailable));
        }
        Ok(issued)
    }

    /// Delete one exact key, then settle only from the owner's raw inventory.
    async fn revoke_key(
        &self,
        provider_identity: &str,
        key: &str,
        grant: &SecretValue,
        attempt_revoked: &mut AttemptRevocations,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<DirectDisposition, CredentialFailure> {
        use CredentialFailure::{CustodyLost, Retry};

        let dedup_key = (provider_identity.to_owned(), key.to_owned());
        let disposition = if let Some(&prior) = attempt_revoked.get(&dedup_key) {
            prior
        } else {
            let disposition = match self.issuer.revoke(key, grant.expose()).await {
                Ok(()) => DirectDisposition::Revoked,
                // A replay after the original deletion, or a key the provider no
                // longer holds active for this owner.
                Err(KeyIssuerError::Refused(status)) if credential_delete_replay(status, true) => {
                    DirectDisposition::Absent
                }
                Err(error) => return Err(issuer_failure(error)),
            };
            attempt_revoked.insert(dedup_key, disposition);
            disposition
        };
        if !is_current() {
            return Err(CustodyLost);
        }
        // Whatever DELETE answered, only the owner's complete raw inventory
        // proves the exact ID absent or inactive. A rename cannot hide it.
        let active = self
            .issuer
            .owner_has_active_key(key, grant.expose())
            .await
            .map_err(listing_failure)?;
        if active {
            return Err(Retry(AttemptError::Unavailable));
        }
        Ok(disposition)
    }

    /// The sorted provider key IDs of the owner's active keys named by this mint.
    async fn issued_by(
        &self,
        operation: &str,
        grant: &SecretValue,
    ) -> Result<Vec<String>, CredentialFailure> {
        let mut issued: Vec<String> = self
            .owned_keys(grant)
            .await?
            .into_iter()
            .filter(|owned| owned.credential_id == operation)
            .map(|owned| owned.id)
            .collect();
        issued.sort();
        issued.dedup();
        Ok(issued)
    }

    async fn owned_keys(&self, grant: &SecretValue) -> Result<Vec<OwnedKey>, CredentialFailure> {
        self.issuer
            .owned_keys(grant.expose())
            .await
            .map_err(listing_failure)
    }
}

/// A listing that cannot be read completely proves nothing about absence.
pub(in crate::outbox) fn listing_failure(error: ProviderKeyListingError) -> CredentialFailure {
    use CredentialFailure::Retry;

    match error {
        ProviderKeyListingError::Request(error) => {
            map_http_refusal(error.status().map(|s| s.as_u16()))
        }
        ProviderKeyListingError::TooManyBytes { .. }
        | ProviderKeyListingError::TooManyRows { .. }
        | ProviderKeyListingError::InvalidJson(_) => Retry(AttemptError::ProofUnavailable),
    }
}

pub(in crate::outbox) fn issuer_failure(error: KeyIssuerError) -> CredentialFailure {
    use CredentialFailure::{Permanent, Retry};

    match error {
        KeyIssuerError::Unavailable(_) => Retry(AttemptError::Unavailable),
        KeyIssuerError::Refused(status) => map_http_refusal(Some(status)),
        KeyIssuerError::InvalidCredentialId | KeyIssuerError::EmptyGrant => {
            Permanent(AttemptError::InvalidPayload)
        }
        KeyIssuerError::UnexpectedAuthority | KeyIssuerError::ServiceNotGranted(_) => {
            Permanent(AttemptError::AuthorityMismatch)
        }
    }
}

fn map_http_refusal(status: Option<u16>) -> CredentialFailure {
    match credential_http_refusal(status) {
        HttpRefusal::Unavailable => CredentialFailure::Retry(AttemptError::Unavailable),
        HttpRefusal::Reauthorization => {
            CredentialFailure::Retry(AttemptError::ReauthorizationRequired)
        }
        HttpRefusal::AuthorityMismatch => {
            CredentialFailure::Permanent(AttemptError::AuthorityMismatch)
        }
    }
}

pub(super) fn is_digest(value: &str) -> bool {
    history_digest_valid(value.as_bytes())
}
