//! Bind the sealed credentials, the maintenance claims and the mint guards to the issuances of Core Store.
use crate::sandbox::worker::credential_rotation::{
    CredentialIssuanceFence, CredentialMaintenanceGrant,
};
use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::sandbox::{CredentialCustodyError, CredentialIssuance};
use crate::store::outbox_debts::{
    DebtWriter, DispatchReservation, OutboxDebtStore, PreparedMintIdentity, WriterError,
};
use crate::store::sandbox_transactions::{stored_guard, ApplyError, ReviveIssuanceDisposition};
use crate::store::work_schema::credential_maintenance::{
    active_grant_filter, write_active_credential,
};
use crate::telemetry::work::lifecycle::{Transaction, TransactionPhase};
pub(in crate::store) use cma_core_store::credential_issuance::record::decode;
use cma_core_store::credential_issuance::{
    admission::{
        guarded_write, AdmittedIssuance, AdmittedIssuances, IssuanceOwners, IssuedCredential,
    },
    issued::{CredentialVault, IssuedCredentials, OpenedCredential, SealedCredential},
    record::{unavailable, IssuanceWriteError},
};
use cma_core_store::guarded::TransitionOutcome;
use cma_core_store::sandbox_transactions::takeover_guards::recorded;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority};
use mongodb::bson::Document;
use mongodb::{ClientSession, Collection, Database};

use super::{
    custody_store_error, CredentialDocument, CredentialMaterial, MongoSandboxCredentialStore,
};

mod rejected_mint;

/// The maintenance claims and the debts that an issuance reads and writes.
struct IssuanceRecords<'a> {
    database: Database,
    sandboxes: &'a Collection<Document>,
}

impl IssuanceOwners for IssuanceRecords<'_> {
    type Grant = CredentialMaintenanceGrant;
    type Measurement = Transaction;

    // formal: no decision — Start the recorder of one admission.
    fn measure(&self, operation: MajorOpKind) -> Transaction {
        Transaction::begin(operation, TransactionPhase::Admission)
    }

    // formal: blocked — Name the key, the fence and the member of this claim. | Key library | The claim derives its own key. A fence that is no counter has no issuance. | sandbox::worker_tests::work_authority_tests::b1_mongo_contracts::managed_credential_mint_runs_once_through_routed_maintenance
    fn admitted<'g>(
        &self,
        grant: &'g CredentialMaintenanceGrant,
        sandbox: &Sandbox,
        generation: u64,
    ) -> Result<AdmittedIssuance<'g>, CredentialCustodyError> {
        Ok(AdmittedIssuance {
            key: grant
                .effect_keys(sandbox, generation)
                .map_err(unavailable)?
                .credential_issuance_key(),
            fence: u64::try_from(grant.write_fence).map_err(unavailable)?,
            member: &grant.member,
        })
    }

    // formal: no decision — Write the running Sandbox under the filter of its maintenance claim.
    async fn write_active(
        &self,
        grant: &CredentialMaintenanceGrant,
        sandbox: &Sandbox,
        mutation: Document,
        session: &mut ClientSession,
    ) -> Result<TransitionOutcome, IssuanceWriteError> {
        let (fence, predicate) = active_grant_filter(sandbox, grant).map_err(unavailable)?;
        write_active_credential(
            self.sandboxes,
            session,
            sandbox.id.as_str(),
            fence,
            predicate,
            mutation,
        )
        .await
        .map_err(guarded_write)
    }

    // formal: no decision — Forward the guard and the request in the records of the debt owner.
    async fn reserve_guard(
        &self,
        guard: &recorded::GuardRef,
        prepared: &recorded::PreparedMintIdentity,
        session: &mut ClientSession,
    ) -> Result<bool, IssuanceWriteError> {
        let prepared = PreparedMintIdentity {
            provider_identity: prepared.provider_identity.clone(),
            request_digest: prepared.request_digest.clone(),
        };
        reserved(
            OutboxDebtStore::new(&self.database)
                .record_mint_dispatch_intent(session, &stored_guard(guard.clone()), &prepared)
                .await,
        )
    }
}

/// A guard that is already reserved or that another operation took refuses the request.
// formal: blocked — Keep the driver error apart from a refusal and from a damaged guard. | MongoDB driver error | The debt owner decides who holds the guard. This function only names its answers. | store::sandbox_credentials::issuance_record::tests::only_a_free_guard_admits_the_request
fn reserved(answer: Result<DispatchReservation, WriterError>) -> Result<bool, IssuanceWriteError> {
    match answer {
        Ok(DispatchReservation::Reserved) => Ok(true),
        Ok(DispatchReservation::Existing)
        | Err(WriterError::StaleFence | WriterError::Superseded) => Ok(false),
        Err(WriterError::Mongo(error)) => Err(IssuanceWriteError::Driver(error)),
        Err(error) => Err(unavailable(error).into()),
    }
}

/// The credentials that this deployment sealed with its own key.
struct SealedCredentials<'a>(&'a MongoSandboxCredentialStore);

impl CredentialVault for SealedCredentials<'_> {
    type Sealed = CredentialDocument;
    type Opened = CredentialMaterial;

    // formal: no decision — Name the plain fields of the sealed row.
    fn sealed(row: &CredentialDocument) -> SealedCredential<'_> {
        SealedCredential {
            sandbox: &row.sandbox_id,
            owner: &row.owner,
            generation: row.generation,
            source: &row.source,
            key: &row.provider_key_id,
        }
    }

    // formal: no decision — Open the row and keep the text of its error.
    fn open(&self, row: CredentialDocument) -> Result<CredentialMaterial, String> {
        self.0.material(row).map_err(|error| error.to_string())
    }

    // formal: no decision — Name the fields of the opened credential.
    fn opened<'c>(credential: &'c CredentialMaterial, sandbox: &Sandbox) -> OpenedCredential<'c> {
        OpenedCredential {
            sandbox: &credential.sandbox_id,
            owner: &credential.owner,
            source: &credential.source,
            authority: &credential.authority,
            fits_connection: credential.matches_connection(sandbox),
        }
    }
}

impl MongoSandboxCredentialStore {
    #[cfg(test)]
    pub(crate) async fn seed_managed_material_fixture(&self, material: &CredentialMaterial) {
        assert!(material.source.is_managed());
        let document = self.document(material).unwrap();
        self.collection.insert_one(document).await.unwrap();
    }

    #[cfg(test)]
    pub(crate) async fn open_maintenance_fixture(client: &mongodb::Client, database: &str) -> Self {
        let key = crate::store::AuthEncryptionKey::from_base64(
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
        )
        .unwrap();
        Self::open(client, database, "credential-maintenance-fixture", &key)
            .await
            .unwrap()
    }

    // formal: no decision — Name the rows of this store and the records of their owners.
    fn admitted_issuances(&self) -> AdmittedIssuances<'_, CredentialDocument, IssuanceRecords<'_>> {
        AdmittedIssuances {
            client: &self.client,
            sandboxes: &self.sandboxes,
            intents: &self.intents,
            credentials: &self.collection,
            owners: IssuanceRecords {
                database: self.client.database(&self.sandboxes.namespace().db),
                sandboxes: &self.sandboxes,
            },
        }
    }

    // formal: no decision — Forward the request with the rows of this store.
    pub(crate) async fn reserve_issued_credential(
        &self,
        sandbox: &Sandbox,
        authority: CredentialIssuanceFence<'_>,
        intent: &CredentialIssuance,
    ) -> Result<bool, CredentialCustodyError> {
        self.admitted_issuances()
            .reserve(sandbox, authority, intent)
            .await
    }

    /// Returns false when the parent authority or the original intent refused the result.
    // formal: no decision — Forward the issued credential and seal it only after it is accepted.
    pub(crate) async fn accept_issued_credential(
        &self,
        sandbox: &Sandbox,
        authority: CredentialIssuanceFence<'_>,
        intent: &CredentialIssuance,
        material: &CredentialMaterial,
    ) -> Result<bool, CredentialCustodyError> {
        let issued = IssuedCredential {
            sandbox: &material.sandbox_id,
            owner: &material.owner,
            generation: material.authority.generation,
            managed: material.source.is_managed(),
            fits_connection: material.matches_connection(sandbox),
        };
        self.admitted_issuances()
            .accept(sandbox, authority, intent, issued, || {
                self.document(material).map_err(custody_store_error)
            })
            .await
    }

    // formal: no decision — Name the rows of this store and its key.
    fn issued_credentials<'a>(
        &'a self,
        vault: &'a SealedCredentials<'a>,
    ) -> IssuedCredentials<'a, SealedCredentials<'a>> {
        IssuedCredentials {
            sandboxes: &self.sandboxes,
            intents: &self.intents,
            credentials: &self.collection,
            vault,
            valid_key: crate::auth::keys::valid_provider_key_id,
        }
    }

    /// Read original issuance evidence in the caller's R3 transaction.
    // formal: no decision — Forward the rolled back Revive with the rows of this store.
    pub(crate) async fn revive_issuance_for_rollback(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        generation: u64,
    ) -> Result<ReviveIssuanceDisposition, ApplyError> {
        self.issued_credentials(&SealedCredentials(self))
            .of_revive(session, sandbox, ctx, generation)
            .await
    }

    /// Qualify the accepted mint before settling its D1 guard in Phase C.
    /// The caller owns the guarded parent write and transaction resolution.
    // formal: no decision — Forward the published key and name its request for the guard.
    pub(crate) async fn accepted_create_mint_in_session(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
        ctx: &OperationContext,
        authority: &SandboxCredentialAuthority,
    ) -> Result<PreparedMintIdentity, ApplyError> {
        let request = self
            .issued_credentials(&SealedCredentials(self))
            .of_create(session, sandbox, ctx, authority)
            .await?;
        Ok(PreparedMintIdentity {
            provider_identity: request.provider_identity,
            request_digest: request.request_digest,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_free_guard_admits_the_request() {
        assert!(matches!(
            reserved(Ok(DispatchReservation::Reserved)),
            Ok(true)
        ));
        for refused in [
            Ok(DispatchReservation::Existing),
            Err(WriterError::StaleFence),
            Err(WriterError::Superseded),
        ] {
            assert!(matches!(reserved(refused), Ok(false)));
        }
        let driver = mongodb::error::Error::custom("connection closed");
        assert!(matches!(
            reserved(Err(WriterError::Mongo(driver))),
            Err(IssuanceWriteError::Driver(_))
        ));
        for error in [
            WriterError::Invalid("payload"),
            WriterError::Missing,
            WriterError::DuplicateConflict,
        ] {
            let text = error.to_string();
            assert!(matches!(
                reserved(Err(error)),
                Err(IssuanceWriteError::Custody(CredentialCustodyError::Unavailable(detail)))
                    if detail == text
            ));
        }
    }
}
