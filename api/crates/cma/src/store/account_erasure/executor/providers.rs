//! The managed NyxID key authority and the credential step.
//!
//! A provider read proves absence only when it succeeded and covered every
//! identity this receipt retained. Exact key IDs are checked against the
//! owner's complete raw inventory, so a renamed key cannot hide. A retained
//! Mint operation may never have returned its key ID, so the owner's full
//! issued inventory is qualified by that operation as well. A Mint marker
//! without readable intent is missing proof and keeps the step Pending; an
//! empty list of known IDs never establishes absence on its own.
use super::*;
use crate::auth::keys::KeyIssuer;
use crate::sandbox::OwnerTokenSource;
use futures_util::TryStreamExt;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{doc, Bson, Document};
use std::collections::BTreeSet;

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

    async fn revoke(
        &self,
        owner: &SubjectId,
        custody: Option<&Sandbox>,
        id: &str,
    ) -> Result<(), String> {
        let grant = self.grant(owner, custody).await?;
        match self.issuer.revoke(id, grant.expose()).await {
            Ok(()) | Err(crate::auth::keys::KeyIssuerError::Refused(404 | 409)) => Ok(()),
            Err(error) => Err(error.to_string()),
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
    /// A Mint is marked but its intent cannot be read: no proof is possible.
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
    let aggregate = db
        .collection::<Document>("sandboxes")
        .find_one(doc! {"_id": id})
        .projection(doc! {"credential_issuance_fence": 1})
        .await
        .map_err(|_| unavailable())?;
    let marked = match aggregate
        .as_ref()
        .and_then(|row| row.get("credential_issuance_fence"))
    {
        None => false,
        Some(Bson::Int64(fence)) if *fence >= 0 => *fence > 0,
        Some(_) => {
            retained.missing_proof = true;
            false
        }
    };
    let intent = db
        .collection::<Document>(ISSUANCE)
        .find_one(doc! {"_id": id})
        .await
        .map_err(|_| unavailable())?;
    match intent {
        None => retained.missing_proof |= marked,
        Some(row) => {
            // A late provider reply is staged beside the canonical record.
            match row.get(LATE_PROVIDER_KEY) {
                None => {}
                Some(Bson::String(key)) => {
                    retained.keys.insert(key.clone());
                }
                Some(_) => retained.missing_proof = true,
            }
            // The canonical intent, decoded and validated as custody reads it,
            // must belong to exactly this Sandbox and owner.
            match crate::store::sandbox_credentials::decode_issuance_record(row) {
                Ok(issuance)
                    if issuance.sandbox_id == sandbox.id && issuance.owner == sandbox.owner =>
                {
                    retained.operations.insert(issuance.operation_id);
                }
                _ => retained.missing_proof = true,
            }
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
        collect_targets(debt, &mut retained);
    }
    Ok(retained)
}

/// Every Mint operation and exact key a debt document names, at any depth.
fn collect_targets(document: &Document, retained: &mut Retained) {
    for (field, value) in document {
        match (field.as_str(), value) {
            ("mint_op_id", Bson::String(operation)) => {
                retained.operations.insert(operation.clone());
            }
            ("provider_key_id", Bson::String(key)) => {
                retained.keys.insert(key.clone());
            }
            (_, Bson::Document(nested)) => collect_targets(nested, retained),
            (_, Bson::Array(items)) => {
                for item in items {
                    if let Bson::Document(nested) = item {
                        collect_targets(nested, retained);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Whether the provider proves every retained key and Mint operation inactive.
/// The owner's issued inventory is always read, even with nothing to match.
pub(super) async fn keys_absent(
    executor: &ErasureExecutor,
    owner: &SubjectId,
    custody: Option<&Sandbox>,
    retained: &Retained,
) -> Result<bool, ErasureFailure> {
    if retained.missing_proof {
        return Ok(false);
    }
    let issued = executor
        .keys
        .issued_keys(owner, custody)
        .await
        .map_err(|_| unavailable())?;
    if issued
        .iter()
        .any(|key| retained.operations.contains(&key.operation) || retained.keys.contains(&key.id))
    {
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
pub(super) async fn revoke_credentials(
    executor: &ErasureExecutor,
    deletion: &AccountDeletion,
    subject: &SubjectId,
    checkpoint: &checkpoint::Checkpoint,
) -> Result<StepOutcome, ErasureFailure> {
    // Sandbox rows may already be erased; their Mint operations were checkpointed.
    let mut retained = known(deletion, checkpoint);
    for sandbox in owner_sandboxes(executor, subject).await? {
        if &sandbox.owner == subject {
            let custody = retained_issuances(&executor.db, &sandbox).await?;
            if !keys_absent(executor, subject, Some(&sandbox), &custody).await? {
                revoke_active(executor, subject, Some(&sandbox), &custody).await?;
                return Ok(pending(deletion.inventory.clone(), checkpoint));
            }
            retained.extend(custody);
        }
    }
    if !keys_absent(executor, subject, None, &retained).await? {
        // Revoke each surviving key by its exact ID, as Op 9 does; only a
        // fresh owner inventory on the next run can complete the step.
        revoke_active(executor, subject, None, &retained).await?;
        return Ok(pending(deletion.inventory.clone(), checkpoint));
    }
    let counts = BTreeMap::from([("keys".to_owned(), retained.keys.len() as u64)]);
    Ok(done(deletion.inventory.clone(), counts, checkpoint))
}

/// Revoke every active key the provider attributes to a retained Mint
/// operation or exact key ID. Deletion is idempotent per key ID, so a replay or
/// a concurrent Op 9 revocation converges on the same provider state.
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
    let mut targets: BTreeSet<String> = issued
        .into_iter()
        .filter(|key| {
            retained.operations.contains(&key.operation) || retained.keys.contains(&key.id)
        })
        .map(|key| key.id)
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
