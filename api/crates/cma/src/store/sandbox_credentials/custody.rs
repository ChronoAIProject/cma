use super::*;

#[async_trait::async_trait]
impl SandboxCredentialCustody for MongoSandboxCredentialStore {
    async fn requires_no_resend(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<bool, CredentialCustodyError> {
        if self
            .intents
            .find_one(doc! {"_id":sandbox.id.as_str()})
            .await
            .map_err(|_| {
                CredentialCustodyError::Unavailable("issuance custody unavailable".into())
            })?
            .is_some()
        {
            return Ok(true);
        }
        Ok(self
            .sandboxes
            .find_one(doc! {"_id":sandbox.id.as_str(),"document_schema_version":3_i64})
            .await
            .map_err(|_| CredentialCustodyError::Unavailable("work floor unavailable".into()))?
            .is_some())
    }

    async fn issuance(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<Option<crate::sandbox::CredentialIssuance>, CredentialCustodyError> {
        issuance::read(self, sandbox).await
    }
    async fn begin_issuance(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        intent: &crate::sandbox::CredentialIssuance,
    ) -> Result<bool, CredentialCustodyError> {
        issuance::begin(self, sandbox, intent).await
    }
    async fn accept_issuance(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        intent: &crate::sandbox::CredentialIssuance,
        material: &CredentialMaterial,
    ) -> Result<(), CredentialCustodyError> {
        issuance::accept(self, sandbox, intent, material).await
    }
    async fn observe_issuance(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        intent: &crate::sandbox::CredentialIssuance,
        observation: crate::sandbox::IssuanceObservation,
        _now: std::time::SystemTime,
    ) -> Result<(), CredentialCustodyError> {
        issuance::observe(self, sandbox, intent, observation).await
    }

    async fn insert(&self, material: CredentialMaterial) -> Result<(), CredentialCustodyError> {
        if material.source.is_managed() {
            return Err(CredentialCustodyError::Unavailable(
                "managed credential custody requires protected issuance".into(),
            ));
        }
        let document = self.document(&material).map_err(custody_store_error)?;
        self.collection
            .insert_one(document)
            .await
            .map(|_| ())
            .map_err(|error| {
                if crate::store::sandbox_mongo::is_duplicate_key(&error) {
                    CredentialCustodyError::Duplicate
                } else {
                    CredentialCustodyError::Unavailable(error.to_string())
                }
            })
    }

    async fn get(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialCustodyError> {
        self.collection
            .find_one(doc! { "_id": credential_id(sandbox_id, generation) })
            .await
            .map_err(|error| CredentialCustodyError::Unavailable(error.to_string()))?
            .map(|document| {
                self.material(document)
                    .map_err(|error| CredentialCustodyError::Corrupt(error.to_string()))
            })
            .transpose()
    }

    async fn list(
        &self,
        sandbox_id: &SandboxId,
    ) -> Result<Vec<CredentialMaterial>, CredentialCustodyError> {
        use futures_util::TryStreamExt as _;

        let mut cursor = self
            .collection
            .find(doc! { "sandbox_id": sandbox_id.as_str() })
            .sort(doc! { "generation": 1 })
            .await
            .map_err(|error| CredentialCustodyError::Unavailable(error.to_string()))?;
        let mut rows = Vec::new();
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|error| CredentialCustodyError::Unavailable(error.to_string()))?
        {
            rows.push(
                self.material(document)
                    .map_err(|error| CredentialCustodyError::Corrupt(error.to_string()))?,
            );
        }
        Ok(rows)
    }

    async fn delete(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<(), CredentialCustodyError> {
        self.collection
            .delete_one(doc! { "_id": credential_id(sandbox_id, generation) })
            .await
            .map(|_| ())
            .map_err(|error| CredentialCustodyError::Unavailable(error.to_string()))
    }

    #[cfg(test)]
    async fn queue_revocation(
        &self,
        revocation: CredentialRevocation,
    ) -> Result<(), CredentialCustodyError> {
        validate_revocation(&revocation).map_err(custody_store_error)?;
        let document = RevocationDocument {
            id: revocation_id(&revocation.sandbox_id, &revocation.provider_key_id),
            document_schema_version: DOCUMENT_SCHEMA_VERSION,
            sandbox_id: revocation.sandbox_id.0,
            owner: revocation.owner.0,
            provider_key_id: revocation.provider_key_id,
        };
        match self.revocations.insert_one(document.clone()).await {
            Ok(_) => Ok(()),
            Err(error) if crate::store::sandbox_mongo::is_duplicate_key(&error) => {
                let existing = self
                    .revocations
                    .find_one(doc! { "_id": &document.id })
                    .await
                    .map_err(|error| CredentialCustodyError::Unavailable(error.to_string()))?;
                match existing {
                    Some(existing) if existing == document => Ok(()),
                    Some(_) => Err(CredentialCustodyError::Corrupt(
                        "credential revocation identity was reused".into(),
                    )),
                    None => Err(CredentialCustodyError::Unavailable(
                        "credential revocation raced but no durable debt remained".into(),
                    )),
                }
            }
            Err(error) => Err(CredentialCustodyError::Unavailable(error.to_string())),
        }
    }

    async fn revocations(
        &self,
        sandbox_id: &SandboxId,
    ) -> Result<Vec<CredentialRevocation>, CredentialCustodyError> {
        use futures_util::TryStreamExt as _;

        let mut cursor = self
            .revocations
            .find(doc! { "sandbox_id": sandbox_id.as_str() })
            .sort(doc! { "_id": 1 })
            .await
            .map_err(|error| CredentialCustodyError::Unavailable(error.to_string()))?;
        let mut rows = Vec::new();
        while let Some(document) = cursor
            .try_next()
            .await
            .map_err(|error| CredentialCustodyError::Unavailable(error.to_string()))?
        {
            rows.push(
                self.revocation(document)
                    .map_err(|error| CredentialCustodyError::Corrupt(error.to_string()))?,
            );
        }
        Ok(rows)
    }

    async fn delete_revocation(
        &self,
        sandbox_id: &SandboxId,
        provider_key_id: &str,
    ) -> Result<(), CredentialCustodyError> {
        self.revocations
            .delete_one(doc! { "_id": revocation_id(sandbox_id, provider_key_id) })
            .await
            .map(|_| ())
            .map_err(|error| CredentialCustodyError::Unavailable(error.to_string()))
    }
}

use crate::store::outbox_debts::{
    CredentialTarget, DebtCandidate, DebtPayload, SealedCredentialAuthority,
    SealedCredentialTargetAuthority, WriterError,
};
use futures_util::StreamExt as _;
use layer2_core::{
    sandbox::{Sandbox, SandboxCredentialAuthority, SandboxStatus},
    CompensationDebtKind,
};
use mongodb::{bson, ClientSession, Database};

fn retirement_authority_error() -> WriterError {
    WriterError::Invalid("retired credential custody authority")
}

pub(crate) async fn finalize_retired_credential_custody(
    session: &mut ClientSession,
    database: &Database,
    debt: &DebtCandidate,
    authority: Option<&SealedCredentialAuthority>,
) -> Result<(), WriterError> {
    if debt.kind != CompensationDebtKind::CredentialRevoke {
        return Err(retirement_authority_error());
    }
    let sandbox_id = SandboxId(debt.sandbox_id.clone());
    let parent = database
        .collection::<Document>("sandboxes")
        .find_one(doc! {
            "_id": sandbox_id.as_str(),
            "owner": debt.owner_id.as_str(),
            "status": {"$in": ["retiring", "retired"]},
            "owner_slot_released": true,
        })
        .session(&mut *session)
        .await?
        .ok_or(WriterError::Superseded)?;
    let (sandbox, _, seal) =
        crate::store::sandbox_transactions::atomic_retire::Seal::read_snapshot(&parent)
            .map_err(|_| retirement_authority_error())?;
    if !seal.authorizes_credential_debt(&parent, debt) {
        return Err(WriterError::Superseded);
    }
    if sandbox.id != sandbox_id
        || sandbox.owner != debt.owner_id
        || !matches!(
            sandbox.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        )
        || !sandbox.credential.source.is_managed()
    {
        return Err(retirement_authority_error());
    }
    let targets = match &debt.payload {
        DebtPayload::Credentials(targets) => targets.as_slice(),
        DebtPayload::MigratedCredential {
            mint: Some(mint),
            key_ids,
            unobserved: false,
        } if key_ids.is_empty() => std::slice::from_ref(mint),
        _ => return Err(retirement_authority_error()),
    };
    if targets.is_empty() {
        return Err(retirement_authority_error());
    }
    if let Some(authority) = authority {
        authority
            .validate(&debt.owner_id, &sandbox_id, targets)
            .map_err(|_| retirement_authority_error())?;
    }
    let issuance = database
        .collection::<Document>(issuance::COLLECTION)
        .find_one(doc! {"_id": sandbox_id.as_str()})
        .session(&mut *session)
        .await?
        .map(issuance_record::decode)
        .transpose()
        .map_err(|_| retirement_authority_error())?;
    if issuance
        .as_ref()
        .is_some_and(|row| row.owner != debt.owner_id || row.sandbox_id != sandbox_id)
    {
        return Err(retirement_authority_error());
    }
    for target in targets {
        let lineage = authority
            .and_then(|sealed| sealed.targets.iter().find(|entry| &entry.target == target));
        let generation = qualify_retired_target(issuance.as_ref(), target, lineage)?;
        if let CredentialTarget::Key {
            provider_key_id, ..
        } = target
        {
            delete_retired_key(session, database, &sandbox, provider_key_id, generation).await?;
        }
    }
    Ok(())
}

fn qualify_retired_target(
    issuance: Option<&crate::sandbox::CredentialIssuance>,
    target: &CredentialTarget,
    lineage: Option<&SealedCredentialTargetAuthority>,
) -> Result<Option<u64>, WriterError> {
    use crate::sandbox::{IssuanceIdentity, IssuanceState};
    let (expected_issuer, mint) = match target {
        CredentialTarget::Mint {
            mint_op_id,
            provider_identity,
            request_digest,
        } => (provider_identity, Some((mint_op_id, request_digest))),
        CredentialTarget::Key {
            provider_identity,
            provider_key_id,
        } => {
            if !valid_provider_key_id(provider_key_id) {
                return Err(retirement_authority_error());
            }
            (provider_identity, None)
        }
    };
    let captured = lineage.and_then(|entry| entry.issuance.as_ref());
    if captured.is_none() && mint.is_none() {
        return Ok(issuance
            .filter(|row| {
                row.state == IssuanceState::Accepted
                    && matches!(&row.identity, IssuanceIdentity::Prepared { provider_identity, .. } if provider_identity == expected_issuer)
            })
            .map(|row| row.generation));
    }
    if let Some(issued) = issuance.filter(|row| {
        captured.is_some_and(|reference| {
            reference.generation == row.generation || reference.mint_op_id == row.operation_id
        }) || mint.is_some_and(|(op, _)| op == &row.operation_id)
    }) {
        let IssuanceIdentity::Prepared {
            provider_identity,
            request_digest,
        } = &issued.identity
        else {
            return Err(retirement_authority_error());
        };
        if expected_issuer != provider_identity
            || mint
                .is_some_and(|(op, digest)| op != &issued.operation_id || digest != request_digest)
            || captured.is_some_and(|reference| {
                reference.generation != issued.generation
                    || reference.mint_op_id != issued.operation_id
                    || &reference.request_digest != request_digest
            })
            || lineage
                .and_then(|entry| entry.original_grant)
                .is_some_and(|grant| Some(grant) != issued.owner_authority)
        {
            return Err(retirement_authority_error());
        }
    }
    Ok(captured.map(|reference| reference.generation))
}

async fn delete_retired_key(
    session: &mut ClientSession,
    database: &Database,
    sandbox: &Sandbox,
    key: &str,
    generation: Option<u64>,
) -> Result<(), WriterError> {
    let material = database.collection::<CredentialDocument>(SANDBOX_CREDENTIALS);
    let identity = doc! {"sandbox_id": sandbox.id.as_str(), "provider_key_id": key};
    let mut query = identity.clone();
    if let Some(generation) = generation {
        query =
            doc! {"$or": [identity.clone(), doc! {"_id": credential_id(&sandbox.id, generation)}]};
    }
    let mut rows = material.find(query).limit(2).session(&mut *session).await?;
    if let Some(row) = rows.next(&mut *session).await.transpose()? {
        let current_generation =
            u64::try_from(row.generation).map_err(|_| retirement_authority_error())?;
        if rows.next(&mut *session).await.transpose()?.is_some()
            || row.document_schema_version != DOCUMENT_SCHEMA_VERSION
            || row.owner != sandbox.owner.as_str()
            || row.sandbox_id != sandbox.id.as_str()
            || row.provider_key_id != key
            || !row.source.is_managed()
            || current_generation == 0
            || generation != Some(current_generation)
            || row.id != credential_id(&sandbox.id, current_generation)
        {
            return Err(retirement_authority_error());
        }
        if material
            .delete_one(doc! {
                "_id": row.id, "owner": sandbox.owner.as_str(), "sandbox_id": sandbox.id.as_str(),
                "provider_key_id": key, "generation": row.generation,
            })
            .session(&mut *session)
            .await?
            .deleted_count
            != 1
        {
            return Err(WriterError::Superseded);
        }
    }
    let revocations = database.collection::<RevocationDocument>(SANDBOX_CREDENTIAL_REVOCATIONS);
    let id = revocation_id(&sandbox.id, key);
    let mut rows = revocations
        .find(doc! {"$or": [identity, doc! {"_id": &id}]})
        .limit(2)
        .session(&mut *session)
        .await?;
    if let Some(row) = rows.next(&mut *session).await.transpose()? {
        if rows.next(&mut *session).await.transpose()?.is_some()
            || row.document_schema_version != DOCUMENT_SCHEMA_VERSION
            || row.owner != sandbox.owner.as_str()
            || row.sandbox_id != sandbox.id.as_str()
            || row.provider_key_id != key
            || generation.is_none()
            || row.id != id
        {
            return Err(retirement_authority_error());
        }
        if revocations
            .delete_one(doc! {
                "_id": &id, "owner": sandbox.owner.as_str(), "sandbox_id": sandbox.id.as_str(),
                "provider_key_id": key,
            })
            .session(&mut *session)
            .await?
            .deleted_count
            != 1
        {
            return Err(WriterError::Superseded);
        }
    }
    Ok(())
}

pub(in crate::store) async fn finalize_supplied_retirement_custody(
    session: &mut ClientSession,
    database: &Database,
    sandbox: &Sandbox,
) -> Result<(), WriterError> {
    let expected = &sandbox.credential.source;
    if expected.is_managed() {
        return Err(retirement_authority_error());
    }
    let material = database.collection::<CredentialDocument>(SANDBOX_CREDENTIALS);
    let sandbox_filter = doc! {"sandbox_id": sandbox.id.as_str()};
    if database
        .collection::<Document>(SANDBOX_CREDENTIAL_REVOCATIONS)
        .find_one(sandbox_filter.clone())
        .session(&mut *session)
        .await?
        .is_some()
    {
        return Err(retirement_authority_error());
    }
    let mut rows = material.find(sandbox_filter).session(&mut *session).await?;
    while let Some(row) = rows.next(&mut *session).await.transpose()? {
        let generation = u64::try_from(row.generation).map_err(|_| retirement_authority_error())?;
        let authority = SandboxCredentialAuthority {
            generation,
            provider_key_id: row.provider_key_id,
            provider_state_version: row.provider_state_version,
            issued_at: row.issued_at,
            expires_at: row.expires_at,
            grant_fingerprint: row.grant_fingerprint,
        };
        if row.owner != sandbox.owner.as_str()
            || row.sandbox_id != sandbox.id.as_str()
            || row.document_schema_version != DOCUMENT_SCHEMA_VERSION
            || generation == 0
            || row.id != credential_id(&sandbox.id, generation)
            || &row.source != expected
            || !expected.accepts(&authority)
        {
            return Err(retirement_authority_error());
        }
        if material.delete_one(doc! {
            "_id": row.id, "owner": sandbox.owner.as_str(), "sandbox_id": sandbox.id.as_str(),
            "provider_key_id": &authority.provider_key_id, "generation": row.generation,
            "source": bson::serialize_to_document(&row.source).map_err(|_| retirement_authority_error())?,
        }).session(&mut *session).await?.deleted_count != 1 {
            return Err(WriterError::Superseded);
        }
    }
    Ok(())
}
