use std::collections::BTreeSet;

use layer2_core::sandbox::RetirementAuthorityVersion;

use super::*;
use crate::store::sandbox_credentials::retirement_identity::{
    valid_issuance_digest, valid_issuance_mint_id,
};

pub(crate) const CREDENTIAL_ISSUANCE_AUTHORITY: &str = "credential_issuance_authority";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SealedCredentialAuthority {
    pub owner_id: SubjectId,
    pub sandbox_id: SandboxId,
    pub targets: Vec<SealedCredentialTargetAuthority>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SealedCredentialTargetAuthority {
    pub target: CredentialTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuance: Option<SealedCredentialIssuance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_grant: Option<RetirementAuthorityVersion>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SealedCredentialIssuance {
    pub mint_op_id: String,
    pub request_digest: String,
    pub generation: u64,
}

fn invalid() -> WriterError {
    WriterError::Invalid("sealed credential issuance authority")
}

impl SealedCredentialAuthority {
    pub(in crate::store) fn validate(
        &self,
        owner: &SubjectId,
        sandbox: &SandboxId,
        targets: &[CredentialTarget],
    ) -> Result<(), WriterError> {
        let captured: BTreeSet<_> = self.targets.iter().map(|entry| &entry.target).collect();
        if &self.owner_id != owner
            || &self.sandbox_id != sandbox
            || captured.is_empty()
            || captured.len() != self.targets.len()
            || captured != targets.iter().collect()
        {
            return Err(invalid());
        }
        for entry in &self.targets {
            if entry.connection_ref.as_deref().is_some_and(|reference| {
                reference.is_empty()
                    || reference.len() > 128
                    || reference.chars().any(char::is_whitespace)
            }) || entry
                .original_grant
                .is_some_and(|grant| grant.granted_at_ms == 0)
            {
                return Err(invalid());
            }
            match &entry.issuance {
                Some(issuance) => issuance.validate(&entry.target)?,
                None if entry.original_grant.is_some() || entry.connection_ref.is_some() => {
                    return Err(invalid());
                }
                None => {}
            }
        }
        Ok(())
    }
}

impl SealedCredentialIssuance {
    fn validate(&self, target: &CredentialTarget) -> Result<(), WriterError> {
        let provider_identity = match target {
            CredentialTarget::Key {
                provider_identity, ..
            } => provider_identity,
            CredentialTarget::Mint {
                mint_op_id,
                provider_identity,
                request_digest,
            } if mint_op_id == &self.mint_op_id && request_digest == &self.request_digest => {
                provider_identity
            }
            CredentialTarget::Mint { .. } => return Err(invalid()),
        };
        if self.generation == 0
            || signed(self.generation).is_err()
            || !valid_issuance_mint_id(&self.mint_op_id)
            || !valid_issuance_digest(provider_identity)
            || !valid_issuance_digest(&self.request_digest)
        {
            return Err(invalid());
        }
        Ok(())
    }
}

pub(crate) fn decode_sealed_credential_authority(
    row: &Document,
) -> Result<Option<SealedCredentialAuthority>, WriterError> {
    let Some(raw) = row.get(CREDENTIAL_ISSUANCE_AUTHORITY) else {
        return Ok(None);
    };
    let lineage: SealedCredentialAuthority =
        mongodb::bson::deserialize_from_bson(raw.clone()).map_err(|_| invalid())?;
    super::settlement::verify_stored_identity(row).map_err(|_| invalid())?;
    let origin = super::settlement::native_origin(row)
        .map_err(|_| invalid())?
        .ok_or_else(invalid)?;
    if row.get_str("kind").ok() != Some(CREDENTIAL.as_str()) {
        return Err(invalid());
    }
    let DebtPayload::Credentials(targets) =
        super::row_state::decode_payload(row, CREDENTIAL, Some(&origin)).map_err(|_| invalid())?
    else {
        return Err(invalid());
    };
    let raw_targets = row
        .get_document("payload")
        .and_then(|payload| payload.get_array("targets"))
        .map_err(|_| invalid())?;
    if raw_targets.len() != targets.len() {
        return Err(invalid());
    }
    lineage.validate(&origin.owner_id, &origin.sandbox_id, &targets)?;
    Ok(Some(lineage))
}

impl OutboxDebtStore {
    /// Insert pending debts and attach the sealed credential authority to a newly
    /// inserted Retire credential row in the same insert, avoiding a post-insert
    /// readback and update round-trip.
    pub(in crate::store) async fn upsert_pending_with_credential_authority(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        intents: &[PendingIntent],
        now_ms: i64,
        mut seal_credential: Option<
            impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
        >,
    ) -> Result<Vec<InsertOutcome>, WriterError> {
        if intents.is_empty() && seal_credential.is_none() {
            return Ok(Vec::new());
        }
        let row = self.aggregate(tx, origin).await?;
        let mut outcomes = Vec::with_capacity(intents.len());
        for intent in intents {
            Self::authorize_pending_intent(&row, &origin.resource, intent)?;
            let build = if matches!(intent, PendingIntent::CredentialRevoke(_)) {
                seal_credential.take()
            } else {
                None
            };
            if let Some(build) = build {
                let PendingIntent::CredentialRevoke(targets) = intent.clone().validated(origin)?
                else {
                    return Err(invalid());
                };
                let authority = build(targets.clone());
                authority.validate(&origin.owner_id, &origin.sandbox_id, &targets)?;
                let encoded_targets = mongodb::bson::serialize_to_bson(&targets)
                    .map_err(|_| WriterError::Invalid("target BSON"))?;
                let mut envelope = origin.envelope(CREDENTIAL)?;
                envelope.insert("payload", doc! {"targets": encoded_targets});
                envelope.insert("source_guard", Bson::Null);
                let outcome = self
                    .insert_with_extra(
                        tx,
                        envelope,
                        Some((CREDENTIAL_ISSUANCE_AUTHORITY, encode(&authority)?)),
                        PENDING,
                        now_ms,
                    )
                    .await?;
                if outcome == InsertOutcome::Existing(GUARD) {
                    return Err(WriterError::DuplicateConflict);
                }
                if outcome != InsertOutcome::Inserted {
                    self.seal_credential_authority(tx, origin, |_| authority)
                        .await?;
                }
                outcomes.push(outcome);
            } else {
                outcomes.push(self.put_pending(tx, origin, intent, None, now_ms).await?);
            }
        }
        if let Some(build) = seal_credential {
            self.seal_credential_authority(tx, origin, build).await?;
        }
        Ok(outcomes)
    }

    /// Seal the newly written Retire credential row in the same transaction.
    /// A transferred predecessor keeps its own immutable identity.
    pub(in crate::store) async fn seal_credential_authority(
        &self,
        tx: &mut ClientSession,
        origin: &Origin,
        build: impl FnOnce(Vec<CredentialTarget>) -> SealedCredentialAuthority,
    ) -> Result<(), WriterError> {
        let envelope = origin.envelope(CREDENTIAL)?;
        let row = self
            .rows
            .find_one(envelope.clone())
            .session(&mut *tx)
            .await?
            .ok_or(WriterError::Missing)?;
        let DebtPayload::Credentials(targets) =
            super::row_state::decode_payload(&row, CREDENTIAL, Some(origin))?
        else {
            return Err(invalid());
        };
        let authority = build(targets.clone());
        authority.validate(&origin.owner_id, &origin.sandbox_id, &targets)?;
        if let Some(existing) = decode_sealed_credential_authority(&row)? {
            return if existing == authority {
                Ok(())
            } else {
                Err(WriterError::DuplicateConflict)
            };
        }
        let mut filter = envelope;
        filter.insert("status", PENDING.as_str());
        filter.insert(CREDENTIAL_ISSUANCE_AUTHORITY, doc! {"$exists": false});
        if self
            .rows
            .update_one(
                filter,
                doc! {"$set": {CREDENTIAL_ISSUANCE_AUTHORITY: encode(&authority)?}},
            )
            .session(tx)
            .await?
            .matched_count
            != 1
        {
            return Err(WriterError::Superseded);
        }
        Ok(())
    }
}
