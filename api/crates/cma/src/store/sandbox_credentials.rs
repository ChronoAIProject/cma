//! Encrypted custody for one-time NyxID values awaiting sandbox delivery.

pub(super) mod approval;
pub(in crate::store) mod binding;
pub(super) mod custody;
#[cfg(test)]
mod fixtures;
pub(super) mod issuance;
pub(in crate::store) mod issuance_record;
#[cfg(test)]
mod provided_tests;
pub(super) mod purge {
    use crate::auth::keys::CredentialRetirementReceipt;
    use cma_core_store::credential_issuance::{purge, record::decode_receipt};
    use layer2_core::sandbox::Sandbox;
    use mongodb::{bson::Document, ClientSession, Database};

    pub(in crate::store) async fn required(
        database: &Database,
        aggregate: &Document,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<bool, mongodb::error::Error> {
        purge::required(database, aggregate, sandbox, session, |row, intent| {
            matches!(
                decode_receipt(row, intent, CredentialRetirementReceipt::matches),
                Ok(Some(_))
            )
        })
        .await
    }
}
pub(super) mod retirement_expiry;
mod subscription;

use cma_core_store::credential_custody::{
    self as rows, credential_indexes, custody_error as custody_store_error, revocation_indexes,
    CredentialCipher, CredentialCustody, CredentialParts, CredentialRow, OpenedCredential,
};
pub(in crate::store) use cma_core_store::retired_credentials::identity::credential_id;
use cma_core_store::retired_credentials::identity::RevocationDocument;
use layer2_core::{SandboxId, StoreError, SubjectId};
use mongodb::bson::{doc, Document};
use mongodb::{Client, Collection};

use crate::auth::keys::valid_provider_key_id;
use crate::auth::persistence::SecretValue;
use crate::sandbox::{
    CredentialCustodyError, CredentialMaterial, CredentialRevocation, SandboxCredentialCustody,
};

use super::durability::majority_collection;
use super::encryption::{AuthCipher, AuthEncryptionKey, CipherEnvelope};
use super::schema::ensure_collections;
#[cfg(test)]
use super::schema::DOCUMENT_SCHEMA_VERSION;

pub(in crate::store) use cma_core_store::credential_issuance::{
    CREDENTIALS as SANDBOX_CREDENTIALS, REVOCATIONS as SANDBOX_CREDENTIAL_REVOCATIONS,
};
const CREDENTIAL_KIND: &str = "sandbox-credential";

pub(in crate::store) fn decode_issuance_record(
    row: Document,
) -> Result<crate::sandbox::CredentialIssuance, CredentialCustodyError> {
    issuance_record::decode(row)
}

type CredentialDocument = CredentialRow<CipherEnvelope>;

/// The key of this deployment, as far as Sandbox credentials need it.
struct CustodyCipher<'a>(&'a AuthCipher);

impl CredentialCipher for CustodyCipher<'_> {
    type Sealed = CipherEnvelope;
    type Secret = SecretValue;

    fn seal(&self, id: &str, secret: &SecretValue) -> Result<CipherEnvelope, StoreError> {
        let secret = secret.expose();
        self.0.seal(CREDENTIAL_KIND, id.as_bytes(), "value", secret)
    }

    fn open(&self, id: &str, sealed: CipherEnvelope) -> Result<SecretValue, StoreError> {
        let opened = self.0.open(CREDENTIAL_KIND, id.as_bytes(), "value", sealed);
        opened.map(SecretValue::new)
    }

    fn digest(secret: &SecretValue) -> String {
        CredentialMaterial::digest(secret)
    }

    fn valid_key(key: &str) -> bool {
        valid_provider_key_id(key)
    }
}

pub(crate) struct MongoSandboxCredentialStore {
    client: Client,
    sandboxes: Collection<mongodb::bson::Document>,
    intents: Collection<mongodb::bson::Document>,
    collection: Collection<CredentialDocument>,
    revocations: Collection<RevocationDocument>,
    cipher: AuthCipher,
}

impl MongoSandboxCredentialStore {
    /// Read exact custody inside the caller's lineage transaction.
    pub(crate) async fn get_in_session(
        &self,
        sandbox: &SandboxId,
        generation: u64,
        session: &mut mongodb::ClientSession,
    ) -> Result<Option<CredentialMaterial>, StoreError> {
        let credential = self
            .custody()
            .read_in_session(sandbox, generation, session)
            .await?;
        Ok(credential.map(opened_material))
    }

    #[cfg(test)]
    pub(super) async fn open(
        client: &Client,
        database: &str,
        deployment: &str,
        key: &AuthEncryptionKey,
    ) -> Result<Self, StoreError> {
        let database = client.database(database);
        let database = &database;
        Self::prepare_schema(database).await?;
        Self::handles(database, deployment, key)
    }

    pub(super) async fn prepare_schema(database: &mongodb::Database) -> Result<(), StoreError> {
        ensure_collections(
            database,
            &[
                SANDBOX_CREDENTIALS,
                SANDBOX_CREDENTIAL_REVOCATIONS,
                issuance::COLLECTION,
            ],
        )
        .await?;
        let collection: mongodb::Collection<Document> =
            majority_collection(database, SANDBOX_CREDENTIALS);
        let revocations: mongodb::Collection<Document> =
            majority_collection(database, SANDBOX_CREDENTIAL_REVOCATIONS);
        crate::store::schema::startup_indexes(&collection, credential_indexes())
            .await
            .map_err(|error| {
                StoreError::Unavailable(format!("sandbox credential index: {error}"))
            })?;
        crate::store::schema::startup_indexes(&revocations, revocation_indexes())
            .await
            .map_err(|error| {
                StoreError::Unavailable(format!("sandbox credential revocation index: {error}"))
            })?;
        Ok(())
    }

    pub(super) fn handles(
        database: &mongodb::Database,
        deployment: &str,
        key: &AuthEncryptionKey,
    ) -> Result<Self, StoreError> {
        let collection = majority_collection(database, SANDBOX_CREDENTIALS);
        let revocations = majority_collection(database, SANDBOX_CREDENTIAL_REVOCATIONS);
        Ok(Self {
            client: database.client().clone(),
            sandboxes: majority_collection(database, "sandboxes"),
            intents: majority_collection(database, issuance::COLLECTION),
            collection,
            revocations,
            cipher: AuthCipher::new(deployment, key)?,
        })
    }

    fn custody(&self) -> CredentialCustody<'_, CustodyCipher<'_>> {
        CredentialCustody {
            credentials: &self.collection,
            revocations: &self.revocations,
            cipher: CustodyCipher(&self.cipher),
        }
    }

    fn document(&self, material: &CredentialMaterial) -> Result<CredentialDocument, StoreError> {
        rows::seal(&CustodyCipher(&self.cipher), &material_parts(material))
    }

    fn material(&self, document: CredentialDocument) -> Result<CredentialMaterial, StoreError> {
        rows::open(&CustodyCipher(&self.cipher), document).map(opened_material)
    }
}

fn material_parts(material: &CredentialMaterial) -> CredentialParts<'_, SecretValue> {
    CredentialParts {
        sandbox: &material.sandbox_id,
        owner: &material.owner,
        source: &material.source,
        authority: &material.authority,
        route: material.github_route.as_ref(),
        secret: &material.value,
    }
}

fn opened_material(credential: OpenedCredential<SecretValue>) -> CredentialMaterial {
    CredentialMaterial {
        source: credential.source,
        sandbox_id: credential.sandbox,
        owner: credential.owner,
        authority: credential.authority,
        value: credential.secret,
        github_route: credential.route,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_ids_are_generation_scoped() {
        assert_eq!(
            credential_id(&SandboxId("sbx_test".into()), 7),
            "sbx_test:00000000000000000007"
        );
    }

    #[test]
    fn custody_store_failures_keep_their_retryability() {
        assert!(matches!(
            custody_store_error(StoreError::Unavailable("offline".into())),
            CredentialCustodyError::Unavailable(_)
        ));
        assert!(matches!(
            custody_store_error(StoreError::Malformed("bad row".into())),
            CredentialCustodyError::Corrupt(_)
        ));
    }
}
