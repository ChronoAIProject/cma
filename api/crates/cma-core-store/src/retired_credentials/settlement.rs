//! Give up every stored credential of a retired Sandbox inside the caller's transaction.

use cma_sandbox_domain::outbox_debt::CredentialTarget;
use cma_types::CompensationDebtKind;
use layer2_core::sandbox::{
    RetirementAuthorityVersion, Sandbox, SandboxCredentialAuthority, SandboxCredentialSource,
};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{self, doc, Document};
use mongodb::{ClientSession, Collection};
use serde::de::DeserializeOwned;

use super::identity::{credential_id, ProviderKeyCheck, RetirementMaterial, RevocationDocument};
use super::key::{acknowledged, delete_retired_key, RetiredKey};
use super::rules::retired_credential_generation;
use super::settlement_rules::{
    debt_names, retired_generation, retired_issuance_belongs, retired_parent_settles,
    supplied_removal, supplied_row_matches, DebtNames, DebtPayloadShape, RecordedMint,
    RetiredGeneration, RetiredParent, RetiredTarget, SealedMint, SuppliedRemoval, SuppliedRow,
};
use super::RetiredCredentialError;
use crate::credential_issuance::{record, CredentialIssuance};
use crate::outbox_debt_storage::SealedCredentialAuthority;

/// One credential that a debt names, with what the retirement recorded about it.
#[derive(Debug, Clone, Copy)]
pub struct RetiredCredential<'a> {
    pub target: RetiredTarget<'a>,
    /// The provider key, when the debt names one.
    pub key: Option<&'a str>,
    pub sealed: Option<SealedMint<'a>>,
    pub connection_ref: Option<&'a str>,
    pub grant: Option<RetirementAuthorityVersion>,
}

/// Project a named credential and its matching retained retirement evidence.
#[doc(hidden)]
// formal: blocked — Use the exact target, the first equal authority entry and the supplied provider key validator. | Provider key library | The sealed_target_position rule identifies the first exact entry. The boundary checks both target variants and the original key validator. | retired_settlement::a_named_credential_keeps_its_own_sealed_authority
pub fn retired_credential<'a>(
    target: &'a CredentialTarget,
    authority: Option<&'a SealedCredentialAuthority<RetirementAuthorityVersion>>,
    valid_provider_key_id: ProviderKeyCheck,
) -> RetiredCredential<'a> {
    let lineage = authority.and_then(|sealed| {
        let index = super::settlement_rules::sealed_target_position(&sealed.targets, target)?;
        sealed.targets.get(index)
    });
    let (named, key) = match target {
        CredentialTarget::Mint {
            mint_op_id,
            provider_identity,
            request_digest,
        } => (
            RetiredTarget::Mint {
                operation: mint_op_id,
                issuer: provider_identity,
                digest: request_digest,
            },
            None,
        ),
        CredentialTarget::Key {
            provider_identity,
            provider_key_id,
        } => (
            RetiredTarget::Key {
                issuer: provider_identity,
                valid: valid_provider_key_id(provider_key_id),
            },
            Some(provider_key_id.as_str()),
        ),
    };
    RetiredCredential {
        target: named,
        key,
        sealed: lineage
            .and_then(|entry| entry.issuance.as_ref())
            .map(|issuance| SealedMint {
                operation: &issuance.mint_op_id,
                digest: &issuance.request_digest,
                generation: issuance.generation,
            }),
        connection_ref: lineage.and_then(|entry| entry.connection_ref.as_deref()),
        grant: lineage.and_then(|entry| entry.original_grant),
    }
}

/// The debt of a retired Sandbox. A debt without credentials is refused.
pub struct RetiredDebt<'a> {
    pub sandbox: &'a SandboxId,
    pub owner: &'a SubjectId,
    pub credentials: &'a [RetiredCredential<'a>],
}

/// What a debt carries. `T` names one credential.
pub enum CarriedCredentials<'a, T> {
    Listed(&'a [T]),
    /// A debt from before the lists, with its request and the number of keys found beside it.
    Migrated {
        request: Option<&'a T>,
        keys: usize,
        unobserved: bool,
    },
    Other,
}

/// When a retirement recorded an authority, `recorded` says whether it fits these credentials.
// formal: core — Give out the credentials of the payload, or none of them. | retired_credentials::settlement_rules::debt_names
pub fn named_credentials<'a, T>(
    kind: CompensationDebtKind,
    payload: CarriedCredentials<'a, T>,
    recorded: impl FnOnce(&[T]) -> Option<bool>,
) -> Result<&'a [T], RetiredCredentialError> {
    let (shape, carried) = match payload {
        CarriedCredentials::Listed(credentials) => (DebtPayloadShape::Listed, credentials),
        CarriedCredentials::Migrated {
            request,
            keys,
            unobserved,
        } => (
            DebtPayloadShape::Migrated {
                request: request.is_some(),
                keys,
                unobserved,
            },
            request.map_or(&[][..], std::slice::from_ref),
        ),
        CarriedCredentials::Other => (DebtPayloadShape::Other, &[][..]),
    };
    match debt_names(kind, shape, recorded(carried)) {
        DebtNames::Named => Ok(carried),
        DebtNames::Nothing => Ok(&[]),
        DebtNames::Refused => Err(RetiredCredentialError::Custody),
    }
}

/// The stored rows of every Sandbox credential.
pub struct RetiredCredentials {
    pub sandboxes: Collection<Document>,
    pub issuances: Collection<Document>,
    pub materials: Collection<RetirementMaterial>,
    pub revocations: Collection<RevocationDocument>,
}

impl RetiredCredentials {
    /// `parent` reads the retired Sandbox from its row and says whether it still owes this debt.
    // formal: core — Remove each named key with its own generation from the retired Sandbox that still owes the debt. | retired_credentials::settlement_rules::retired_parent_settles
    pub async fn settle(
        &self,
        session: &mut ClientSession,
        debt: &RetiredDebt<'_>,
        parent: impl FnOnce(&Document) -> Result<Sandbox, RetiredCredentialError>,
        provider_key: ProviderKeyCheck,
    ) -> Result<(), RetiredCredentialError> {
        let row = self
            .sandboxes
            .find_one(retired_parent_filter(debt))
            .session(&mut *session)
            .await?
            .ok_or(RetiredCredentialError::Superseded)?;
        let sandbox = parent(&row)?;
        if !retired_parent_settles(RetiredParent {
            sandboxes: (sandbox.id.as_str(), debt.sandbox.as_str()),
            owners: (sandbox.owner.as_str(), debt.owner.as_str()),
            status: sandbox.status,
            managed: sandbox.credential.source.is_managed(),
            named: !debt.credentials.is_empty(),
        }) {
            return Err(RetiredCredentialError::Custody);
        }
        let issuance = self.issuance(session, debt).await?;
        for credential in debt.credentials {
            let generation = credential_generation(issuance.as_ref(), credential)?;
            if let Some(key) = credential.key {
                let retired = RetiredKey {
                    sandbox: debt.sandbox,
                    owner: debt.owner,
                    key,
                    generation,
                    sealed_generation: credential.sealed.map(|sealed| sealed.generation),
                    connection_ref: credential.connection_ref,
                };
                let (materials, revocations) = (&self.materials, &self.revocations);
                delete_retired_key(session, materials, revocations, &retired, provider_key).await?;
            }
        }
        Ok(())
    }

    // formal: core — Read the stored issuance of the debt's own Sandbox and owner. | retired_credentials::settlement_rules::retired_issuance_belongs
    async fn issuance(
        &self,
        session: &mut ClientSession,
        debt: &RetiredDebt<'_>,
    ) -> Result<Option<CredentialIssuance>, RetiredCredentialError> {
        let row = self
            .issuances
            .find_one(doc! {"_id": debt.sandbox.as_str()})
            .session(&mut *session)
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let issuance = record::decode(row).map_err(|_| RetiredCredentialError::Custody)?;
        if !retired_issuance_belongs(
            (issuance.sandbox_id.as_str(), debt.sandbox.as_str()),
            (issuance.owner.as_str(), debt.owner.as_str()),
        ) {
            return Err(RetiredCredentialError::Custody);
        }
        Ok(Some(issuance))
    }
}

// formal: no decision — Name the retired Sandbox of this owner whose place is free again.
fn retired_parent_filter(debt: &RetiredDebt<'_>) -> Document {
    doc! {
        "_id": debt.sandbox.as_str(),
        "owner": debt.owner.as_str(),
        "status": {"$in": ["retiring", "retired"]},
        "owner_slot_released": true,
    }
}

#[doc(hidden)]
// formal: core — Compare the named credential with the stored issuance. | retired_credentials::settlement_rules::retired_generation
pub fn credential_generation(
    issuance: Option<&CredentialIssuance>,
    credential: &RetiredCredential<'_>,
) -> Result<Option<u64>, RetiredCredentialError> {
    let recorded = issuance.map(|issuance| RecordedMint {
        operation: &issuance.operation_id,
        generation: issuance.generation,
        identity: &issuance.identity,
        state: issuance.state,
        same_grant: same_grant(credential.grant, issuance),
    });
    match retired_generation(credential.target, credential.sealed, recorded) {
        RetiredGeneration::Known(generation) => Ok(generation),
        RetiredGeneration::Refused => Err(RetiredCredentialError::Custody),
    }
}

// formal: no decision — Compare a recorded grant with the one of the issuance. A retirement without a recorded grant names no other.
fn same_grant(grant: Option<RetirementAuthorityVersion>, issuance: &CredentialIssuance) -> bool {
    grant.is_none_or(|grant| Some(grant) == issuance.owner_authority)
}

/// A stored credential that a person supplied, without its secret.
pub struct SuppliedCredential<'c> {
    pub id: &'c str,
    pub schema: i64,
    pub sandbox: &'c str,
    pub owner: &'c str,
    pub generation: i64,
    pub source: &'c SandboxCredentialSource,
    pub key: &'c str,
    pub state_version: i64,
    pub issued_at: &'c str,
    pub expires_at: &'c str,
    pub grant_fingerprint: &'c str,
}

/// The stored rows of the credentials that people supplied.
pub struct SuppliedCredentials<'a, C: Send + Sync> {
    pub materials: &'a Collection<C>,
    pub revocations: &'a Collection<Document>,
    pub stored: fn(&C) -> SuppliedCredential<'_>,
}

impl<C: DeserializeOwned + Send + Sync> SuppliedCredentials<'_, C> {
    // formal: core — Remove every supplied credential of the Sandbox when none waits for a revocation. | retired_credentials::settlement_rules::supplied_removal
    pub async fn remove(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
    ) -> Result<(), RetiredCredentialError> {
        let filter = doc! {"sandbox_id": sandbox.id.as_str()};
        let managed = sandbox.credential.source.is_managed();
        let mut revocation = None;
        loop {
            match supplied_removal(managed, revocation) {
                SuppliedRemoval::Refuse => return Err(RetiredCredentialError::Custody),
                SuppliedRemoval::ReadRevocations => {
                    let found = self
                        .revocations
                        .find_one(filter.clone())
                        .session(&mut *session)
                        .await?;
                    revocation = Some(found.is_some());
                }
                SuppliedRemoval::Remove => break,
            }
        }
        let mut rows = self.materials.find(filter).session(&mut *session).await?;
        while let Some(row) = rows.next(&mut *session).await.transpose()? {
            let removal = supplied_removal_filter(sandbox, &(self.stored)(&row))?;
            let deleted = self
                .materials
                .delete_one(removal)
                .session(&mut *session)
                .await?;
            acknowledged(deleted.deleted_count)?;
        }
        Ok(())
    }
}

#[doc(hidden)]
// formal: core — Name exactly the stored row after it is compared with its Sandbox. | retired_credentials::settlement_rules::supplied_row_matches
pub fn supplied_removal_filter(
    sandbox: &Sandbox,
    stored: &SuppliedCredential<'_>,
) -> Result<Document, RetiredCredentialError> {
    let generation =
        retired_credential_generation(stored.generation).ok_or(RetiredCredentialError::Custody)?;
    let expected = &sandbox.credential.source;
    let id = credential_id(&sandbox.id, generation);
    if !supplied_row_matches(SuppliedRow {
        schema: stored.schema,
        ids: (stored.id, &id),
        sandboxes: (stored.sandbox, sandbox.id.as_str()),
        owners: (stored.owner, sandbox.owner.as_str()),
        same_source: stored.source == expected,
        accepted: expected.accepts(&supplied_authority(stored, generation)),
    }) {
        return Err(RetiredCredentialError::Custody);
    }
    let source =
        bson::serialize_to_document(stored.source).map_err(|_| RetiredCredentialError::Custody)?;
    Ok(doc! {
        "_id": stored.id, "owner": sandbox.owner.as_str(), "sandbox_id": sandbox.id.as_str(),
        "provider_key_id": stored.key, "generation": stored.generation, "source": source,
    })
}

// formal: no decision — Copy the fields that the source compares with its own key.
fn supplied_authority(
    stored: &SuppliedCredential<'_>,
    generation: u64,
) -> SandboxCredentialAuthority {
    SandboxCredentialAuthority {
        generation,
        provider_key_id: stored.key.to_owned(),
        provider_state_version: stored.state_version,
        issued_at: stored.issued_at.to_owned(),
        expires_at: stored.expires_at.to_owned(),
        grant_fingerprint: stored.grant_fingerprint.to_owned(),
    }
}
