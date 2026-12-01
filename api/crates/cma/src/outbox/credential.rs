//! Settle managed credential debt from the original issuer evidence.

use crate::{
    auth::{keys::KeyIssuer, persistence::SecretValue},
    sandbox::OwnerTokenSource,
    store::outbox_debts::{AttemptError, CredentialTarget},
};
use cma_am_auth::auth::keys::{valid_provider_key_id, KeyIssuerError};
use layer2_core::{DerivedOpKey, SubjectId};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CredentialFailure {
    Retry(AttemptError),
    Permanent(AttemptError),
    CustodyLost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub(crate) enum ExactKeyDisposition {
    Pending,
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

/// The key-only path needs a positive issuer receipt for this exact key.
/// A generic successful HTTP response or a key-list miss is insufficient.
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
}

impl CredentialRetirement<'_> {
    /// Called after the durable debt claim commits. The worker owns the
    /// guarded publication and the retry schedule for the returned disposition.
    pub(crate) async fn retire_credential(
        &self,
        owner: &SubjectId,
        target: &CredentialTarget,
        effect_key: Option<&DerivedOpKey>,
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
        let grant = self
            .grants
            .token_for(owner)
            .await
            .map_err(|_| Retry(AttemptError::Unavailable))?
            .ok_or(Retry(AttemptError::ReauthorizationRequired))?;
        if !is_current() {
            return Err(CustodyLost);
        }
        let proof = match target {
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
                serde_json::to_vec(&receipt).map_err(|_| Permanent(AttemptError::InvalidPayload))?
            }
        };
        if !is_current() {
            return Err(CustodyLost);
        }
        Ok(format!("{:x}", Sha256::digest(proof)))
    }
}

fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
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
