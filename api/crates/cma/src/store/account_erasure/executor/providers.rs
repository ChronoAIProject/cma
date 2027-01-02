//! The managed NyxID key authority and the credential step.
//!
//! A provider read proves absence only when it succeeded and covered every
//! identity this receipt retained. Exact key IDs are checked against the
//! owner's complete raw inventory, so a renamed key cannot hide. A retained
//! Mint operation may never have returned its key ID, so the owner's full
//! issued inventory is qualified by that operation as well. A Mint marker
//! without readable intent is missing proof and keeps the step Pending; an
//! empty list of known IDs never establishes absence on its own.
use super::super::erasure_finality_rules::{
    credential_step, issuer_revoke_acknowledged, CredentialStep,
};
use super::super::provider_custody_rules::{
    issuance_aggregate_matches, issuance_fence, retained_mint, CanonicalMint, MintObservation,
    MintRetention,
};
use super::super::provider_inventory_rules::{
    matching_provider_keys, provider_read_allowed, ProviderKeyMatch,
};
use super::super::retirement_executor_rules::release_owner;
use super::*;
use crate::auth::keys::KeyIssuer;
use crate::sandbox::OwnerTokenSource;
use futures_util::TryStreamExt;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{doc, Bson, Document};
use mongodb::options::ReadConcern;
use std::collections::BTreeSet;

mod debt;
use debt::collect_debt_targets;

/// The managed Mint intents, keyed by Sandbox (`sandbox_credentials::issuance`).
const ISSUANCE: &str = "sandbox_credential_issuance";
/// A provider key ID a late Mint reply staged on the intent (`late_mint`).
const LATE_PROVIDER_KEY: &str = "late_provider_key_id";

/// One provider key this deployment issued for the owner, with its Mint operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IssuedKey {
    pub id: String,
    pub operation: String,
}

#[async_trait::async_trait]
pub(crate) trait ManagedKeyAuthority: Send + Sync {
    /// Every key this deployment issued for the owner, as the issuer lists
    /// them under the Sandbox's retained custody grant (the owner's grant once
    /// no Sandbox remains).
    async fn issued_keys(
        &self,
        owner: &SubjectId,
        custody: Option<&Sandbox>,
    ) -> Result<Vec<IssuedKey>, String>;
    /// Whether the owner's complete raw inventory holds this exact key active.
    async fn key_active(
        &self,
        owner: &SubjectId,
        custody: Option<&Sandbox>,
        id: &str,
    ) -> Result<bool, String>;
    /// Revoke one exact key; a key the provider no longer holds is success.
    async fn revoke(
        &self,
        owner: &SubjectId,
        custody: Option<&Sandbox>,
        id: &str,
    ) -> Result<(), String>;
}

/// The NyxID issuer under the owner's retained grant, as credential cleanup uses.
pub(crate) struct IssuerKeyAuthority {
    pub issuer: Arc<KeyIssuer>,
    pub grants: Arc<dyn OwnerTokenSource>,
}

impl IssuerKeyAuthority {
    /// The grant Op 9 credential retirement uses for this custody.
    async fn grant(
        &self,
        owner: &SubjectId,
        custody: Option<&Sandbox>,
    ) -> Result<crate::auth::persistence::SecretValue, String> {
        match custody {
            Some(sandbox) => self.grants.retirement_token(sandbox).await?,
            None => self.grants.token_for(owner).await?,
        }
        .ok_or_else(|| "no retained grant".to_owned())
    }
}

#[async_trait::async_trait]
impl ManagedKeyAuthority for IssuerKeyAuthority {
    async fn issued_keys(
        &self,
        owner: &SubjectId,
        custody: Option<&Sandbox>,
    ) -> Result<Vec<IssuedKey>, String> {
        let grant = self.grant(owner, custody).await?;
        Ok(self
            .issuer
            .owned_keys(grant.expose())
            .await
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|key| IssuedKey {
                id: key.id,
                operation: key.credential_id,
            })
            .collect())
    }

    async fn key_active(
        &self,
        owner: &SubjectId,
        custody: Option<&Sandbox>,
        id: &str,
    ) -> Result<bool, String> {
        let grant = self.grant(owner, custody).await?;
        self.issuer
            .owner_has_active_key(id, grant.expose())
            .await
            .map_err(|error| error.to_string())
    }

    // formal: core — Accept the issuer's successful revoke or its idempotent refusal status. | NyxID issuer | Carry each exact HTTP refusal into the checked rule and preserve every other error. | store::account_erasure::erasure_finality_rules::issuer_revoke_acknowledged
    async fn revoke(
        &self,
        owner: &SubjectId,
        custody: Option<&Sandbox>,
        id: &str,
    ) -> Result<(), String> {
        let grant = self.grant(owner, custody).await?;
        match self.issuer.revoke(id, grant.expose()).await {
            Ok(()) => Ok(()),
            Err(error) => {
                let status = match &error {
                    crate::auth::keys::KeyIssuerError::Refused(status) => Some(*status),
                    _ => None,
                };
                if issuer_revoke_acknowledged(status) {
                    Ok(())
                } else {
                    Err(error.to_string())
                }
            }
        }
    }
}

/// The managed identities a receipt must prove absent at the provider.
#[derive(Debug, Default)]
pub(super) struct Retained {
    /// Exact provider key IDs ever observed.
    pub keys: BTreeSet<String>,
    /// Mint operations, whether or not they returned a key ID.
    pub operations: BTreeSet<String>,
    /// A Mint may have been dispatched without a usable request identity.
    pub missing_proof: bool,
}

impl Retained {
    pub(super) fn extend(&mut self, other: Retained) {
        self.keys.extend(other.keys);
        self.operations.extend(other.operations);
        self.missing_proof |= other.missing_proof;
    }
}

/// The managed identities one Sandbox retains: its credential slots, its Mint
/// intent (operation and any late key ID), and its owner debts' Mint and Key
/// targets.
// formal: core — Retain every observed credential identity under the original Sandbox custody. | MongoDB and issuance codec | Preserve absent and malformed issuance separately and bind the canonical Mint to the exact Sandbox and owner. | store::account_erasure::provider_custody_rules::retained_mint
pub(super) async fn retained_issuances(
    db: &Database,
    sandbox: &Sandbox,
) -> Result<Retained, ErasureFailure> {
    let credential = &sandbox.credential;
    let mut retained = Retained {
        keys: credential
            .revoke_debt
            .iter()
            .map(|debt| debt.provider_key_id.clone())
            .chain(
                credential
                    .current
                    .iter()
                    .map(|key| key.provider_key_id.clone()),
            )
            .chain(
                credential
                    .pending
                    .iter()
                    .map(|key| key.provider_key_id.clone()),
            )
            .collect(),
        ..Retained::default()
    };
    let id = sandbox.id.as_str();
    let revision = i64::try_from(sandbox.revision).map_err(|_| unavailable())?;
    let aggregate = db
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": id, "owner": sandbox.owner.as_str(), "revision": revision})
        .projection(doc! {"owner": 1, "revision": 1, "credential_issuance_fence": 1})
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)?;
    if !issuance_aggregate_matches(
        aggregate.get_str("owner").ok(),
        aggregate.get_i64("revision").ok(),
        sandbox.owner.as_str(),
        revision,
    ) {
        return Err(unavailable());
    }
    let marked = issuance_fence_marker(aggregate.get("credential_issuance_fence"))?;
    let intent = db
        .collection::<Document>(ISSUANCE)
        .find_one(doc! {"_id": id})
        .await
        .map_err(|_| unavailable())?;
    let canonical = intent.map(|row| {
        // The staged reply can retain a provider key even when the canonical Mint cannot be read.
        match row.get(LATE_PROVIDER_KEY) {
            None => {}
            Some(Bson::String(key)) => {
                retained.keys.insert(key.clone());
            }
            Some(_) => retained.missing_proof = true,
        }
        crate::store::sandbox_credentials::decode_issuance_record(row)
    });
    let mint = match &canonical {
        None => MintObservation::Absent,
        Some(Err(_)) => MintObservation::Unreadable,
        Some(Ok(issuance)) => MintObservation::Read(CanonicalMint {
            sandbox: issuance.sandbox_id.as_str(),
            owner: issuance.owner.as_str(),
            operation: issuance.operation_id.as_str(),
        }),
    };
    match retained_mint(id, sandbox.owner.as_str(), marked, mint) {
        MintRetention::None => {}
        MintRetention::MissingProof => retained.missing_proof = true,
        MintRetention::Operation(operation) => {
            retained.operations.insert(operation.to_owned());
        }
    }
    let debts: Vec<Document> = db
        .collection::<Document>(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
        .find(doc! {"sandbox_id": id})
        .await
        .map_err(|_| unavailable())?
        .try_collect()
        .await
        .map_err(|_| unavailable())?;
    for debt in &debts {
        collect_debt_targets(debt, &mut retained)?;
    }
    Ok(retained)
}

// formal: core — Decode the retained Sandbox issuance marker without losing BSON shape. | BSON projection | Pass absent, Int64 and invalid BSON separately and preserve the existing Sandbox corruption verdict. | store::account_erasure::provider_custody_rules::issuance_fence
fn issuance_fence_marker(value: Option<&Bson>) -> Result<bool, ErasureFailure> {
    let observed = value.map(|value| match value {
        Bson::Int64(fence) => Ok(*fence),
        _ => Err(()),
    });
    issuance_fence(observed).ok_or_else(|| record_failure(Error::InvalidRecord("sandboxes")))
}

// formal: core — Match every listed provider key to its retained Mint or exact key ID. | Retained identity sets | Project the complete returned list and retain the original key IDs selected by the checked rule. | store::account_erasure::provider_inventory_rules::matching_provider_keys
fn issued_key_matches<'a>(issued: &'a [IssuedKey], retained: &Retained) -> Vec<&'a str> {
    let observed: Vec<_> = issued
        .iter()
        .map(|key| ProviderKeyMatch {
            key: key.id.as_str(),
            retained_operation: retained.operations.contains(&key.operation),
            retained_key: retained.keys.contains(&key.id),
        })
        .collect();
    matching_provider_keys(&observed)
}

/// Whether the provider proves every retained key and Mint operation inactive.
/// With complete custody evidence, read the owner's inventory even if no IDs are known.
// formal: core — Clear provider custody only after complete identity evidence and a fresh provider read. | NyxID managed-key authority | Read the actual custody's issued inventory, reject every matching key or Mint, and confirm each retained key in the raw inventory. | store::account_erasure::provider_inventory_rules::provider_read_allowed
pub(super) async fn keys_absent(
    executor: &ErasureExecutor,
    owner: &SubjectId,
    custody: Option<&Sandbox>,
    retained: &Retained,
) -> Result<bool, ErasureFailure> {
    if !provider_read_allowed(retained.missing_proof) {
        return Ok(false);
    }
    let issued = executor
        .keys
        .issued_keys(owner, custody)
        .await
        .map_err(|_| unavailable())?;
    if !issued_key_matches(&issued, retained).is_empty() {
        return Ok(false);
    }
    for key in &retained.keys {
        if executor
            .keys
            .key_active(owner, custody, key)
            .await
            .map_err(|_| unavailable())?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The receipt's known identities: inventoried key IDs and checkpointed Mints.
pub(super) fn known(deletion: &AccountDeletion, checkpoint: &checkpoint::Checkpoint) -> Retained {
    Retained {
        keys: deletion.inventory.pending_key_ids.iter().cloned().collect(),
        operations: checkpoint.mint_operations.iter().cloned().collect(),
        missing_proof: false,
    }
}

/// RevokeCredentials: every inventoried or discovered managed key, and every
/// retained Mint operation of an owner Sandbox, is inactive at the provider.
// formal: core — Finish credential erasure after each owned Sandbox and the final account read confirm absence. | Sandbox store and NyxID authority | Use the exact owner, preserve the first pending Sandbox and retain all successful custody observations for the account check. | store::account_erasure::erasure_finality_rules::credential_step
pub(super) async fn revoke_credentials(
    executor: &ErasureExecutor,
    deletion: &AccountDeletion,
    subject: &SubjectId,
    checkpoint: &checkpoint::Checkpoint,
) -> Result<StepOutcome, ErasureFailure> {
    // Sandbox rows may already be erased; their Mint operations were checkpointed.
    let mut retained = known(deletion, checkpoint);
    for sandbox in owner_sandboxes(executor, subject).await? {
        if !release_owner(sandbox.owner.as_str(), subject.as_str()) {
            continue;
        }
        let custody = retained_issuances(&executor.db, &sandbox).await?;
        let clear = keys_absent(executor, subject, Some(&sandbox), &custody).await?;
        if credential_step(clear, false) != CredentialStep::RetainSandbox {
            revoke_active(executor, subject, Some(&sandbox), &custody).await?;
            return Ok(pending(deletion.inventory.clone(), checkpoint));
        }
        retained.extend(custody);
    }
    let clear = keys_absent(executor, subject, None, &retained).await?;
    if credential_step(clear, true) != CredentialStep::Complete {
        // Only a fresh owner inventory on the next run can complete the step.
        revoke_active(executor, subject, None, &retained).await?;
        return Ok(pending(deletion.inventory.clone(), checkpoint));
    }
    let counts = BTreeMap::from([("keys".to_owned(), retained.keys.len() as u64)]);
    Ok(done(deletion.inventory.clone(), counts, checkpoint))
}

/// Revoke every active key the provider attributes to a retained Mint
/// operation or exact key ID. Deletion is idempotent per key ID, so a replay or
/// a concurrent Op 9 revocation converges on the same provider state.
// formal: core — Revoke each exact provider key attributed to retained custody. | NyxID managed-key authority | Carry the checked issued IDs and each raw active exact ID into the existing ordered, deduplicated revoke loop. | store::account_erasure::provider_inventory_rules::matching_provider_keys
async fn revoke_active(
    executor: &ErasureExecutor,
    owner: &SubjectId,
    custody: Option<&Sandbox>,
    retained: &Retained,
) -> Result<(), ErasureFailure> {
    let issued = executor
        .keys
        .issued_keys(owner, custody)
        .await
        .map_err(|_| unavailable())?;
    let mut targets: BTreeSet<String> = issued_key_matches(&issued, retained)
        .into_iter()
        .map(str::to_owned)
        .collect();
    for key in &retained.keys {
        if executor
            .keys
            .key_active(owner, custody, key)
            .await
            .map_err(|_| unavailable())?
        {
            targets.insert(key.clone());
        }
    }
    for key in &targets {
        executor
            .keys
            .revoke(owner, custody, key)
            .await
            .map_err(|_| unavailable())?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "providers_tests.rs"]
mod tests;
