use super::*;
#[cfg(test)]
use cma_core_store::retired_credentials::identity::revocation_id;

#[async_trait::async_trait]
impl SandboxCredentialCustody for MongoSandboxCredentialStore {
    #[cfg(test)]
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
        cma_core_store::credential_issuance::record::read(
            &self.client,
            &self.intents,
            &self.sandboxes,
            &sandbox.id,
        )
        .await
    }
    #[cfg(test)]
    async fn begin_issuance(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        intent: &crate::sandbox::CredentialIssuance,
    ) -> Result<bool, CredentialCustodyError> {
        issuance::begin(self, sandbox, intent).await
    }
    #[cfg(test)]
    async fn accept_issuance(
        &self,
        sandbox: &layer2_core::sandbox::Sandbox,
        intent: &crate::sandbox::CredentialIssuance,
        material: &CredentialMaterial,
    ) -> Result<(), CredentialCustodyError> {
        issuance::accept(self, sandbox, intent, material).await
    }
    #[cfg(test)]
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
        self.custody().insert(&material_parts(&material)).await
    }

    async fn get(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialCustodyError> {
        let credential = self.custody().read(sandbox_id, generation).await?;
        Ok(credential.map(opened_material))
    }

    async fn list(
        &self,
        sandbox_id: &SandboxId,
    ) -> Result<Vec<CredentialMaterial>, CredentialCustodyError> {
        let credentials = self.custody().list(sandbox_id).await?;
        Ok(credentials.into_iter().map(opened_material).collect())
    }

    #[cfg(test)]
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
        let document = RevocationDocument {
            id: revocation_id(&revocation.sandbox_id, &revocation.provider_key_id),
            document_schema_version: DOCUMENT_SCHEMA_VERSION,
            sandbox_id: revocation.sandbox_id.0,
            owner: revocation.owner.0,
            provider_key_id: revocation.provider_key_id,
        };
        rows::read_revocation(document.clone(), valid_provider_key_id)
            .map_err(custody_store_error)?;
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
        self.custody().waiting_revocations(sandbox_id).await
    }

    #[cfg(test)]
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
    CredentialTarget, DebtCandidate, DebtPayload, SealedCredentialAuthority, WriterError,
};
use crate::store::sandbox_transactions::atomic_retire::Seal;
use cma_core_store::retired_credentials::{
    settlement::{
        named_credentials, CarriedCredentials, RetiredCredential, RetiredCredentials, RetiredDebt,
        SuppliedCredential, SuppliedCredentials,
    },
    settlement_rules::{RetiredTarget, SealedMint},
    RetiredCredentialError,
};
use layer2_core::sandbox::Sandbox;
use mongodb::{ClientSession, Database};

/// Bind a debt and the seal of its Sandbox to the settlement in Core Store.
pub(crate) async fn finalize_retired_credential_custody(
    session: &mut ClientSession,
    database: &Database,
    debt: &DebtCandidate,
    authority: Option<&SealedCredentialAuthority>,
) -> Result<(), WriterError> {
    let sandbox_id = SandboxId(debt.sandbox_id.clone());
    let targets = named_credentials(debt.kind, carried_targets(&debt.payload), |targets| {
        authority.map(|sealed| {
            let fits = sealed.validate(&debt.owner_id, &sandbox_id, targets);
            fits.is_ok()
        })
    })
    .map_err(retirement_writer_error)?;
    let credentials: Vec<_> = targets
        .iter()
        .map(|target| retired_credential(target, authority))
        .collect();
    RetiredCredentials {
        sandboxes: database.collection("sandboxes"),
        issuances: database.collection(issuance::COLLECTION),
        materials: database.collection(SANDBOX_CREDENTIALS),
        revocations: database.collection(SANDBOX_CREDENTIAL_REVOCATIONS),
    }
    .settle(
        session,
        &RetiredDebt {
            sandbox: &sandbox_id,
            owner: &debt.owner_id,
            credentials: &credentials,
        },
        |parent| {
            let (sandbox, _, seal) =
                Seal::read_snapshot(parent).map_err(|_| RetiredCredentialError::Custody)?;
            if seal.authorizes_credential_debt(parent, debt) {
                Ok(sandbox)
            } else {
                Err(RetiredCredentialError::Superseded)
            }
        },
        valid_provider_key_id,
    )
    .await
    .map_err(retirement_writer_error)
}

// formal: blocked — Preserve each retirement settlement refusal at the writer boundary. | MongoDB error | The custody and superseded results keep their names and the driver error is moved intact. | store::sandbox_credentials::custody::tests::the_writer_retains_each_retirement_refusal
pub(in crate::store) fn retirement_writer_error(error: RetiredCredentialError) -> WriterError {
    match error {
        RetiredCredentialError::Custody => {
            WriterError::Invalid("retired credential custody authority")
        }
        RetiredCredentialError::Superseded => WriterError::Superseded,
        RetiredCredentialError::Mongo(error) => WriterError::Mongo(error),
    }
}

fn carried_targets(payload: &DebtPayload) -> CarriedCredentials<'_, CredentialTarget> {
    match payload {
        DebtPayload::Credentials(targets) => CarriedCredentials::Listed(targets),
        DebtPayload::MigratedCredential {
            mint,
            key_ids,
            unobserved,
        } => CarriedCredentials::Migrated {
            request: mint.as_ref(),
            keys: key_ids.len(),
            unobserved: *unobserved,
        },
        _ => CarriedCredentials::Other,
    }
}

fn retired_credential<'a>(
    target: &'a CredentialTarget,
    authority: Option<&'a SealedCredentialAuthority>,
) -> RetiredCredential<'a> {
    let lineage =
        authority.and_then(|sealed| sealed.targets.iter().find(|entry| &entry.target == target));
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

pub(in crate::store) async fn finalize_supplied_retirement_custody(
    session: &mut ClientSession,
    database: &Database,
    sandbox: &Sandbox,
) -> Result<(), WriterError> {
    SuppliedCredentials {
        materials: &database.collection(SANDBOX_CREDENTIALS),
        revocations: &database.collection(SANDBOX_CREDENTIAL_REVOCATIONS),
        stored: supplied_credential,
    }
    .remove(session, sandbox)
    .await
    .map_err(retirement_writer_error)
}

fn supplied_credential(row: &CredentialDocument) -> SuppliedCredential<'_> {
    SuppliedCredential {
        id: &row.id,
        schema: row.document_schema_version,
        sandbox: &row.sandbox_id,
        owner: &row.owner,
        generation: row.generation,
        source: &row.source,
        key: &row.provider_key_id,
        state_version: row.provider_state_version,
        issued_at: &row.issued_at,
        expires_at: &row.expires_at,
        grant_fingerprint: &row.grant_fingerprint,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        carried_targets, named_credentials, retirement_writer_error, CredentialTarget, DebtPayload,
        RetiredCredentialError, WriterError,
    };
    use layer2_core::CompensationDebtKind::{ChannelUnbind, CredentialRevoke};

    #[test]
    fn the_writer_retains_each_retirement_refusal() {
        assert!(matches!(
            retirement_writer_error(RetiredCredentialError::Custody),
            WriterError::Invalid("retired credential custody authority")
        ));
        assert!(matches!(
            retirement_writer_error(RetiredCredentialError::Superseded),
            WriterError::Superseded
        ));
        let driver = mongodb::error::Error::custom("retirement read");
        let WriterError::Mongo(driver) =
            retirement_writer_error(RetiredCredentialError::Mongo(driver))
        else {
            panic!("the driver error keeps its variant");
        };
        assert_eq!(driver.get_custom::<&str>(), Some(&"retirement read"));
    }

    #[test]
    fn a_stored_debt_names_its_exact_credential_targets() {
        let mint = CredentialTarget::Mint {
            mint_op_id: "mint_93111111-1111-4111-8111-111111111111".into(),
            provider_identity: "issuer".into(),
            request_digest: "1".repeat(64),
        };
        let key = CredentialTarget::Key {
            provider_identity: "issuer".into(),
            provider_key_id: "key_one".into(),
        };
        let targets = [key, mint.clone()];
        let listed = DebtPayload::Credentials(targets.to_vec());
        let named = named_credentials(CredentialRevoke, carried_targets(&listed), |carried| {
            assert_eq!(carried, targets.as_slice());
            Some(true)
        });
        assert_eq!(named.unwrap(), targets.as_slice());
        assert!(matches!(
            named_credentials(ChannelUnbind, carried_targets(&listed), |_| Some(true)),
            Err(RetiredCredentialError::Custody)
        ));

        let migrated = |mint, key_ids, unobserved| DebtPayload::MigratedCredential {
            mint,
            key_ids,
            unobserved,
        };
        let observed = migrated(Some(mint.clone()), vec![], false);
        let named = named_credentials(CredentialRevoke, carried_targets(&observed), |carried| {
            assert_eq!(carried, std::slice::from_ref(&mint));
            None
        });
        assert_eq!(named.unwrap(), std::slice::from_ref(&mint));

        for payload in [
            migrated(Some(mint.clone()), vec![], true),
            migrated(Some(mint), vec!["key_one".into()], false),
            migrated(None, vec![], false),
            DebtPayload::Channels(vec![]),
        ] {
            let named =
                named_credentials(CredentialRevoke, carried_targets(&payload), |_| Some(true));
            assert!(named.unwrap().is_empty(), "{payload:?}");
        }
    }
}
