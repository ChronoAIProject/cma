//! Settle managed credential debt from the original issuer evidence.

use crate::{
    auth::{keys::KeyIssuer, persistence::SecretValue},
    sandbox::OwnerTokenSource,
    store::outbox_debts::{AttemptError, AttemptResult, CredentialTarget, DebtCandidate},
};
use cma_am_auth::auth::keys::{
    valid_provider_key_id, KeyIssuerError, OwnedKey, ProviderKeyListingError,
};
use layer2_core::{DerivedOpKey, SubjectId};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CredentialFailure {
    Retry(AttemptError),
    Permanent(AttemptError),
    CustodyLost,
}

/// The evidence an issuer can supply that a managed credential is retired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CredentialSettlement {
    /// The issuer serves exact retirement receipts for mints and keys.
    Receipts,
    /// The issuer serves only key creation, listing and deletion. The exact key
    /// is deleted under the owner's grant, and settlement requires the owner's
    /// complete active key listing to no longer contain it.
    DirectRevocation,
}

impl CredentialSettlement {
    pub(crate) fn from_receipts(enabled: bool) -> Self {
        if enabled {
            Self::Receipts
        } else {
            Self::DirectRevocation
        }
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "snake_case")]
enum DirectDisposition {
    Revoked,
    Absent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum ExactKeyDisposition {
    Pending,
    // Only fixture issuers return an exact key retirement receipt.
    #[cfg(test)]
    Revoked,
}

#[derive(Clone, Debug, serde::Serialize)]
pub(crate) struct ExactKeyReceipt {
    pub provider_identity: String,
    pub owner: SubjectId,
    pub key_id: String,
    pub receipt_id: String,
    pub revision: u64,
    pub disposition: ExactKeyDisposition,
}

/// With receipt settlement, the key-only path needs a positive issuer receipt
/// for this exact key. A generic successful HTTP response or a key-list miss is
/// insufficient there.
#[async_trait::async_trait]
pub(crate) trait ExactKeyRetirement: Send + Sync {
    async fn revoke_with_receipt(
        &self,
        owner: &SubjectId,
        provider_identity: &str,
        key_id: &str,
        grant: &SecretValue,
        effect_key: Option<&DerivedOpKey>,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<ExactKeyReceipt, CredentialFailure>;
}

pub(crate) struct CredentialRetirement<'a> {
    pub issuer: &'a KeyIssuer,
    pub grants: &'a dyn OwnerTokenSource,
    pub exact_keys: Option<&'a dyn ExactKeyRetirement>,
    pub settlement: CredentialSettlement,
}

impl<'a> From<&'a super::worker::CredentialEffects> for CredentialRetirement<'a> {
    fn from(effects: &'a super::worker::CredentialEffects) -> Self {
        Self {
            issuer: &effects.issuer,
            grants: effects.grants.as_ref(),
            exact_keys: effects.exact_keys.as_deref(),
            settlement: effects.settlement,
        }
    }
}

/// Retire every target of one claimed credential debt. Without automated
/// owner reauthorization recovery, a debt parked for reauthorization is held
/// before any grant or issuer request, and one that newly needs it is held
/// instead of retried, so only an explicit operator resume reopens it.
pub(crate) async fn deliver(
    effects: Option<&super::worker::CredentialEffects>,
    store: &crate::store::outbox_debts::OutboxDebtStore,
    row: &DebtCandidate,
    targets: &[CredentialTarget],
    current: &(dyn Fn() -> bool + Send + Sync),
) -> Result<AttemptResult, CredentialFailure> {
    use CredentialFailure::{Permanent, Retry};

    if targets.is_empty() {
        return Err(Permanent(AttemptError::InvalidPayload));
    }
    let effects = effects.ok_or(Retry(AttemptError::Unavailable))?;
    let hold = AttemptResult::Hold {
        error: AttemptError::ReauthorizationRequired,
    };
    if row.reauthorization_parked && !effects.reauthorization_recovery {
        return Ok(hold);
    }
    let gated = row.reauthorization_parked || row.reauthorization_admission.is_some();
    let qualified = if gated && effects.reauthorization_recovery {
        match reauthorization::qualify(effects.grants.as_ref(), store, row).await? {
            reauthorization::Qualified::Readmit(admission) => {
                return Ok(AttemptResult::Readmit { admission })
            }
            reauthorization::Qualified::Send(token) => Some(token),
            reauthorization::Qualified::Original => None,
        }
    } else {
        None
    };
    let retirement = CredentialRetirement::from(effects);
    let mut receipts = Vec::with_capacity(targets.len());
    for target in targets {
        let key = row.effect_key("revoke", &digest(target)?);
        match retirement
            .retire_with(
                &row.owner_id,
                target,
                key.as_ref(),
                qualified.as_ref(),
                current,
            )
            .await
        {
            Ok(receipt) => receipts.push(receipt),
            Err(Retry(AttemptError::ReauthorizationRequired))
                if !effects.reauthorization_recovery =>
            {
                return Ok(hold)
            }
            Err(failure) => return Err(failure),
        }
    }
    Ok(AttemptResult::Settled {
        evidence_id: digest(&receipts)?,
    })
}

mod reauthorization;

fn digest<T: serde::Serialize + ?Sized>(value: &T) -> Result<String, CredentialFailure> {
    layer3_adapter::provider_request_digest(&value)
        .map_err(|_| CredentialFailure::Permanent(AttemptError::InvalidPayload))
}

impl CredentialRetirement<'_> {
    /// Called after the durable debt claim commits. The worker owns the
    /// guarded publication and the retry schedule for the returned disposition.
    /// The worker always retires through `retire_with`; this entry without a
    /// qualified token remains for direct effect tests.
    #[cfg(test)]
    pub(crate) async fn retire_credential(
        &self,
        owner: &SubjectId,
        target: &CredentialTarget,
        effect_key: Option<&DerivedOpKey>,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<String, CredentialFailure> {
        self.retire_with(owner, target, effect_key, None, is_current)
            .await
    }

    /// Retire one target, sending with a reauthorization-qualified token
    /// when one was admitted under the live claim.
    async fn retire_with(
        &self,
        owner: &SubjectId,
        target: &CredentialTarget,
        effect_key: Option<&DerivedOpKey>,
        qualified: Option<&SecretValue>,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<String, CredentialFailure> {
        use CredentialFailure::{CustodyLost, Permanent, Retry};

        let provider_identity = match target {
            CredentialTarget::Mint {
                provider_identity,
                request_digest,
                ..
            } => {
                if !is_digest(request_digest) {
                    return Err(Permanent(AttemptError::InvalidPayload));
                }
                provider_identity
            }
            CredentialTarget::Key {
                provider_identity,
                provider_key_id,
            } => {
                // Both supplied Sandbox credentials and binding credentials
                // use this local custody namespace rather than issuer key IDs.
                if provider_key_id.starts_with("provided-") {
                    return Err(Permanent(AttemptError::AuthorityMismatch));
                }
                if !valid_provider_key_id(provider_key_id)
                    || matches!(provider_key_id.as_str(), "." | "..")
                {
                    return Err(Permanent(AttemptError::InvalidPayload));
                }
                provider_identity
            }
        };
        if provider_identity != &self.issuer.provider_identity() {
            return Err(Permanent(AttemptError::AuthorityMismatch));
        }
        if !is_current() {
            return Err(CustodyLost);
        }
        let grant = match qualified {
            Some(token) => token.clone(),
            None => self
                .grants
                .token_for(owner)
                .await
                .map_err(|_| Retry(AttemptError::Unavailable))?
                .ok_or(Retry(AttemptError::ReauthorizationRequired))?,
        };
        if !is_current() {
            return Err(CustodyLost);
        }
        let proof = match self.settlement {
            CredentialSettlement::Receipts => match target {
                CredentialTarget::Mint {
                    mint_op_id,
                    request_digest,
                    ..
                } => {
                    if matches!(mint_op_id.as_str(), "." | "..") {
                        return Err(Permanent(AttemptError::InvalidPayload));
                    }
                    let receipt = self
                        .issuer
                        .retirement_receipt(mint_op_id, owner, request_digest, grant.expose())
                        .await
                        .map_err(issuer_failure)?
                        .ok_or(Retry(AttemptError::ProofUnavailable))?;
                    serde_json::to_vec(&(provider_identity, receipt))
                        .map_err(|_| Permanent(AttemptError::InvalidPayload))?
                }
                CredentialTarget::Key {
                    provider_key_id, ..
                } => {
                    let receipt = self
                        .exact_keys
                        .ok_or(Retry(AttemptError::ProofUnavailable))?
                        .revoke_with_receipt(
                            owner,
                            provider_identity,
                            provider_key_id,
                            &grant,
                            effect_key,
                            is_current,
                        )
                        .await?;
                    if receipt.provider_identity != *provider_identity
                        || receipt.owner != *owner
                        || receipt.key_id != *provider_key_id
                    {
                        return Err(Permanent(AttemptError::AuthorityMismatch));
                    }
                    if receipt.disposition == ExactKeyDisposition::Pending {
                        return Err(Retry(AttemptError::ProofUnavailable));
                    }
                    if !valid_provider_key_id(&receipt.receipt_id) || receipt.revision == 0 {
                        return Err(Permanent(AttemptError::AuthorityMismatch));
                    }
                    serde_json::to_vec(&receipt)
                        .map_err(|_| Permanent(AttemptError::InvalidPayload))?
                }
            },
            CredentialSettlement::DirectRevocation => {
                self.revoke_directly(owner, provider_identity, target, &grant, is_current)
                    .await?
            }
        };
        if !is_current() {
            return Err(CustodyLost);
        }
        Ok(format!("{:x}", Sha256::digest(proof)))
    }

    /// Revoke the exact issued keys under the owner's grant, then prove from
    /// the owner's complete active key listing that none remains.
    async fn revoke_directly(
        &self,
        owner: &SubjectId,
        provider_identity: &str,
        target: &CredentialTarget,
        grant: &SecretValue,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Vec<u8>, CredentialFailure> {
        use CredentialFailure::Permanent;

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
                let revoked = self.revoke_issued(mint_op_id, grant, is_current).await?;
                serde_json::to_vec(&(
                    "direct_revocation",
                    provider_identity,
                    owner,
                    mint_op_id,
                    request_digest,
                    revoked,
                ))
            }
            CredentialTarget::Key {
                provider_key_id, ..
            } => {
                let disposition = self.revoke_key(provider_key_id, grant, is_current).await?;
                serde_json::to_vec(&(
                    "direct_revocation",
                    provider_identity,
                    owner,
                    provider_key_id,
                    disposition,
                ))
            }
        };
        proof.map_err(|_| Permanent(AttemptError::InvalidPayload))
    }

    /// Delete every active key the original mint issued. A key that is already
    /// gone answers 404; the final listing decides.
    async fn revoke_issued(
        &self,
        operation: &str,
        grant: &SecretValue,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Vec<String>, CredentialFailure> {
        use CredentialFailure::{CustodyLost, Retry};

        let issued = self.issued_by(operation, grant).await?;
        for key in &issued {
            if !is_current() {
                return Err(CustodyLost);
            }
            match self.issuer.revoke(key, grant.expose()).await {
                Ok(()) | Err(KeyIssuerError::Refused(404)) => {}
                Err(error) => return Err(issuer_failure(error)),
            }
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
        key: &str,
        grant: &SecretValue,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<DirectDisposition, CredentialFailure> {
        use CredentialFailure::{CustodyLost, Retry};

        let disposition = match self.issuer.revoke(key, grant.expose()).await {
            Ok(()) => DirectDisposition::Revoked,
            // A replay after the original deletion, or a key the provider no
            // longer holds active for this owner.
            Err(KeyIssuerError::Refused(404 | 409)) => DirectDisposition::Absent,
            Err(error) => return Err(issuer_failure(error)),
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

/// The issuer's credential identifier bound, which names minted keys.
const MAX_CREDENTIAL_ID_BYTES: usize = 128;

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// A listing that cannot be read completely proves nothing about absence.
fn listing_failure(error: ProviderKeyListingError) -> CredentialFailure {
    use CredentialFailure::{Permanent, Retry};

    match error {
        ProviderKeyListingError::Request(error) => match error.status().map(|s| s.as_u16()) {
            Some(401) => Retry(AttemptError::ReauthorizationRequired),
            None | Some(408 | 429 | 500..=599) => Retry(AttemptError::Unavailable),
            Some(_) => Permanent(AttemptError::AuthorityMismatch),
        },
        ProviderKeyListingError::TooManyBytes { .. }
        | ProviderKeyListingError::TooManyRows { .. }
        | ProviderKeyListingError::InvalidJson(_) => Retry(AttemptError::ProofUnavailable),
    }
}

fn issuer_failure(error: KeyIssuerError) -> CredentialFailure {
    use CredentialFailure::{Permanent, Retry};

    match error {
        KeyIssuerError::Unavailable(_) | KeyIssuerError::Refused(408 | 429 | 500..=599) => {
            Retry(AttemptError::Unavailable)
        }
        KeyIssuerError::Refused(401) => Retry(AttemptError::ReauthorizationRequired),
        KeyIssuerError::InvalidCredentialId | KeyIssuerError::EmptyGrant => {
            Permanent(AttemptError::InvalidPayload)
        }
        KeyIssuerError::UnexpectedAuthority
        | KeyIssuerError::ServiceNotGranted(_)
        | KeyIssuerError::Refused(_) => Permanent(AttemptError::AuthorityMismatch),
    }
}

#[cfg(test)]
#[path = "credential_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "credential_direct_tests.rs"]
mod direct_tests;
