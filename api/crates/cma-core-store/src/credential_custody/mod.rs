//! The sealed credentials of a Sandbox that wait for delivery, and the provider keys that wait for revocation.

use futures_util::TryStreamExt as _;
use layer2_core::{
    sandbox::{SandboxCredentialAuthority, SandboxCredentialSource},
    seconds_from_rfc3339, SandboxId, StoreError, SubjectId,
};
use layer3_adapter::GithubCredentialRoute;
use mongodb::{
    bson::{doc, Document},
    options::IndexOptions,
    ClientSession, Collection, IndexModel,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::credential_issuance::CredentialCustodyError;
use crate::retired_credentials::identity::{credential_id, revocation_id, RevocationDocument};
use crate::DOCUMENT_SCHEMA_VERSION;
use rules::{
    credential_fits_source, credential_usable, direct_custody_admitted, recorded_secret_matches,
    sealed_credential, signed_generation, unavailable_detail, waiting_revocation, CustodyCredential,
    CustodyRow, RecordedSecret, RevocationRow,
};

#[doc(hidden)]
pub mod rules;

/// The stored row of a credential. `S` is its sealed secret.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CredentialRow<S> {
    #[serde(rename = "_id")]
    pub id: String,
    pub document_schema_version: i64,
    pub sandbox_id: String,
    pub owner: String,
    pub generation: i64,
    #[serde(
        default,
        skip_serializing_if = "layer2_core::sandbox::SandboxCredentialSource::is_managed"
    )]
    pub source: SandboxCredentialSource,
    pub provider_key_id: String,
    pub provider_state_version: i64,
    pub issued_at: String,
    pub expires_at: String,
    pub grant_fingerprint: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_route: Option<GithubCredentialRoute>,
    pub value: S,
}

/// Seals and opens the secrets. Only the cipher sees them.
pub trait CredentialCipher: Sync {
    type Sealed: Serialize + DeserializeOwned + Send + Sync;
    type Secret: Send + Sync;

    /// Seal the secret for the row with this name.
    fn seal(&self, id: &str, secret: &Self::Secret) -> Result<Self::Sealed, StoreError>;

    fn open(&self, id: &str, sealed: Self::Sealed) -> Result<Self::Secret, StoreError>;

    /// The SHA-256 digest in lowercase hexadecimal.
    fn digest(secret: &Self::Secret) -> String;

    /// Whether the issuer gives out keys of this form.
    fn valid_key(key: &str) -> bool;
}

/// A credential that is about to be used or sealed.
pub struct CredentialParts<'c, S> {
    pub sandbox: &'c SandboxId,
    pub owner: &'c SubjectId,
    pub source: &'c SandboxCredentialSource,
    pub authority: &'c SandboxCredentialAuthority,
    pub route: Option<&'c GithubCredentialRoute>,
    pub secret: &'c S,
}

/// A credential whose row and content were checked.
pub struct OpenedCredential<S> {
    pub sandbox: SandboxId,
    pub owner: SubjectId,
    pub source: SandboxCredentialSource,
    pub authority: SandboxCredentialAuthority,
    pub route: Option<GithubCredentialRoute>,
    pub secret: S,
}

/// A provider key that lost a custody race and waits for its revocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialRevocation {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub provider_key_id: String,
}

// formal: core — Seal a checked credential under its own name. | credential_custody::rules::signed_generation
pub fn seal<C: CredentialCipher>(
    cipher: &C,
    credential: &CredentialParts<'_, C::Secret>,
) -> Result<CredentialRow<C::Sealed>, StoreError> {
    require_usable::<C>(credential)?;
    let authority = credential.authority;
    let id = credential_id(credential.sandbox, authority.generation);
    let generation = signed_generation(authority.generation)
        .ok_or_else(|| StoreError::Malformed("credential generation is too large".into()))?;
    Ok(CredentialRow {
        document_schema_version: DOCUMENT_SCHEMA_VERSION,
        sandbox_id: credential.sandbox.0.clone(),
        owner: credential.owner.0.clone(),
        generation,
        source: credential.source.clone(),
        provider_key_id: authority.provider_key_id.clone(),
        provider_state_version: authority.provider_state_version,
        issued_at: authority.issued_at.clone(),
        expires_at: authority.expires_at.clone(),
        grant_fingerprint: authority.grant_fingerprint.clone(),
        github_route: credential.route.cloned(),
        value: cipher.seal(&id, credential.secret)?,
        id,
    })
}

/// The secret is opened only after the row is checked, and the credential is checked again with it.
// formal: core — Open a row that stands under its own name, then check the whole credential. | credential_custody::rules::sealed_credential
pub fn open<C: CredentialCipher>(
    cipher: &C,
    row: CredentialRow<C::Sealed>,
) -> Result<OpenedCredential<C::Secret>, StoreError> {
    let sandbox = SandboxId(row.sandbox_id);
    // A generation that is not positive is refused below, whatever name it gives.
    let generation = u64::try_from(row.generation).unwrap_or_default();
    let named = credential_id(&sandbox, generation);
    let ids = (row.id.as_str(), named.as_str());
    match sealed_credential(row.document_schema_version, row.generation, ids) {
        CustodyRow::Usable => {}
        CustodyRow::Unsupported => {
            return Err(StoreError::Malformed(
                "sandbox credential document has an unsupported shape".into(),
            ))
        }
        CustodyRow::Renamed => {
            return Err(StoreError::Malformed(
                "sandbox credential id disagrees with its authority".into(),
            ))
        }
    }
    let credential = OpenedCredential {
        sandbox,
        owner: SubjectId(row.owner),
        source: row.source,
        authority: SandboxCredentialAuthority {
            generation,
            provider_key_id: row.provider_key_id,
            provider_state_version: row.provider_state_version,
            issued_at: row.issued_at,
            expires_at: row.expires_at,
            grant_fingerprint: row.grant_fingerprint,
        },
        route: row.github_route,
        secret: cipher.open(&row.id, row.value)?,
    };
    require_usable::<C>(&CredentialParts {
        sandbox: &credential.sandbox,
        owner: &credential.owner,
        source: &credential.source,
        authority: &credential.authority,
        route: credential.route.as_ref(),
        secret: &credential.secret,
    })?;
    Ok(credential)
}

// formal: core — Measure every part of the credential and refuse it as a whole. | Layer 2 credential source and stored times | Compare the credential with its source and read both times. | credential_custody::rules::credential_usable
pub fn require_usable<C: CredentialCipher>(
    credential: &CredentialParts<'_, C::Secret>,
) -> Result<(), StoreError> {
    let (source, authority) = (credential.source, credential.authority);
    if credential_usable(CustodyCredential {
        sandbox: credential.sandbox.as_str(),
        owner: credential.owner.as_str(),
        generation: authority.generation,
        key_valid: C::valid_key(&authority.provider_key_id),
        state_version: authority.provider_state_version,
        fits_source: matches_source(source, authority, credential.route, || {
            C::digest(credential.secret)
        }),
        managed: source.is_managed(),
        issued: seconds_from_rfc3339(&authority.issued_at),
        expires: seconds_from_rfc3339(&authority.expires_at),
        fingerprint: authority.grant_fingerprint.as_bytes(),
    }) {
        Ok(())
    } else {
        Err(StoreError::Malformed(
            "sandbox credential material has an unsupported shape".into(),
        ))
    }
}

/// `digest` gives the SHA-256 digest of the secret. A credential of the platform records none, so none is taken.
// formal: core — Ask the source and the route for their own checks and prove the secret. | Layer 2 credential source and adapter route | The source and the route judge their own content. | credential_custody::rules::credential_fits_source
pub fn matches_source(
    source: &SandboxCredentialSource,
    authority: &SandboxCredentialAuthority,
    route: Option<&GithubCredentialRoute>,
    digest: impl FnOnce() -> String,
) -> bool {
    credential_fits_source(
        source.accepts(authority),
        source.is_managed(),
        route.map(|route| route.is_valid()),
        secret_proved(source, authority, digest),
    )
}

// formal: blocked — Name the place where the source records the digest and compare it. | Layer 2 SandboxCredentialSource | Each of its four variants is exercised by the bridge fixture; the comparison is proved by credential_custody::rules::recorded_secret_matches. | credential_custody::each_source_uses_its_own_digest_evidence
fn secret_proved(
    source: &SandboxCredentialSource,
    authority: &SandboxCredentialAuthority,
    digest: impl FnOnce() -> String,
) -> bool {
    let recorded = match source {
        SandboxCredentialSource::Managed | SandboxCredentialSource::ManagedConnection { .. } => {
            RecordedSecret::Issued
        }
        SandboxCredentialSource::Binding { .. } => {
            RecordedSecret::InKeyName(&authority.provider_key_id)
        }
        SandboxCredentialSource::Provided { key_sha256 } => RecordedSecret::Digest(key_sha256),
    };
    let digest = (!source.is_managed()).then(digest);
    recorded_secret_matches(recorded, digest.as_deref())
}

// formal: core — Accept a stored revocation only as a whole and under its own name. | credential_custody::rules::waiting_revocation
pub fn read_revocation(
    row: RevocationDocument,
    valid_key: impl FnOnce(&str) -> bool,
) -> Result<CredentialRevocation, StoreError> {
    let sandbox = SandboxId(row.sandbox_id);
    let named = revocation_id(&sandbox, &row.provider_key_id);
    match waiting_revocation(RevocationRow {
        schema: row.document_schema_version,
        sandbox: sandbox.as_str(),
        owner: &row.owner,
        key_valid: valid_key(&row.provider_key_id),
        ids: (&row.id, &named),
    }) {
        CustodyRow::Usable => Ok(CredentialRevocation {
            sandbox_id: sandbox,
            owner: SubjectId(row.owner),
            provider_key_id: row.provider_key_id,
        }),
        CustodyRow::Unsupported => Err(StoreError::Malformed(
            "sandbox credential revocation has an unsupported shape".into(),
        )),
        CustodyRow::Renamed => Err(StoreError::Malformed(
            "sandbox credential revocation id disagrees with its authority".into(),
        )),
    }
}

/// The stored rows of every Sandbox credential and of the keys that wait for revocation.
pub struct CredentialCustody<'a, C: CredentialCipher> {
    pub credentials: &'a Collection<CredentialRow<C::Sealed>>,
    pub revocations: &'a Collection<RevocationDocument>,
    pub cipher: C,
}

impl<C: CredentialCipher> CredentialCustody<'_, C> {
    // formal: core — Keep a credential that a person supplied. A used generation is never replaced. | MongoDB driver | The unique name of the row refuses a second credential. | credential_custody::rules::direct_custody_admitted
    pub async fn insert(
        &self,
        credential: &CredentialParts<'_, C::Secret>,
    ) -> Result<(), CredentialCustodyError> {
        if !direct_custody_admitted(credential.source.is_managed()) {
            return Err(CredentialCustodyError::Unavailable(
                "managed credential custody requires protected issuance".into(),
            ));
        }
        let row = seal(&self.cipher, credential).map_err(custody_error)?;
        let inserted = self.credentials.insert_one(row).await;
        inserted.map(|_| ()).map_err(insert_error)
    }

    // formal: no decision — Read the credential of one generation. Opening it checks the row.
    pub async fn read(
        &self,
        sandbox: &SandboxId,
        generation: u64,
    ) -> Result<Option<OpenedCredential<C::Secret>>, CredentialCustodyError> {
        let row = self.credentials.find_one(place(sandbox, generation)).await;
        let row = row.map_err(unavailable)?;
        row.map(|row| self.opened(row)).transpose()
    }

    /// Read the credential inside the transaction that holds its Sandbox.
    // formal: no decision — Read the credential of one generation on the caller's session and keep the error of the row.
    pub async fn read_in_session(
        &self,
        sandbox: &SandboxId,
        generation: u64,
        session: &mut ClientSession,
    ) -> Result<Option<OpenedCredential<C::Secret>>, StoreError> {
        self.credentials
            .find_one(place(sandbox, generation))
            .session(session)
            .await
            .map_err(|_| StoreError::Unavailable("credential custody unavailable".into()))?
            .map(|row| open(&self.cipher, row))
            .transpose()
    }

    // formal: no decision — Read every credential of the Sandbox by generation. The first damaged row ends the read.
    pub async fn list(
        &self,
        sandbox: &SandboxId,
    ) -> Result<Vec<OpenedCredential<C::Secret>>, CredentialCustodyError> {
        let mut rows = self
            .credentials
            .find(doc! { "sandbox_id": sandbox.as_str() })
            .sort(doc! { "generation": 1 })
            .await
            .map_err(unavailable)?;
        let mut credentials = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(unavailable)? {
            credentials.push(self.opened(row)?);
        }
        Ok(credentials)
    }

    // formal: no decision — Read every key of the Sandbox that waits for revocation. The first damaged row ends the read.
    pub async fn waiting_revocations(
        &self,
        sandbox: &SandboxId,
    ) -> Result<Vec<CredentialRevocation>, CredentialCustodyError> {
        let mut rows = self
            .revocations
            .find(doc! { "sandbox_id": sandbox.as_str() })
            .sort(doc! { "_id": 1 })
            .await
            .map_err(unavailable)?;
        let mut waiting = Vec::new();
        while let Some(row) = rows.try_next().await.map_err(unavailable)? {
            waiting.push(read_revocation(row, C::valid_key).map_err(corrupt)?);
        }
        Ok(waiting)
    }

    // formal: no decision — Open one row. A damaged row is reported as such.
    fn opened(
        &self,
        row: CredentialRow<C::Sealed>,
    ) -> Result<OpenedCredential<C::Secret>, CredentialCustodyError> {
        open(&self.cipher, row).map_err(corrupt)
    }
}

// formal: no decision — Name one stored credential.
fn place(sandbox: &SandboxId, generation: u64) -> Document {
    doc! { "_id": credential_id(sandbox, generation) }
}

// formal: no decision — Keep the text of the driver error.
fn unavailable(error: mongodb::error::Error) -> CredentialCustodyError {
    CredentialCustodyError::Unavailable(error.to_string())
}

// formal: no decision — Keep the text of the damage.
fn corrupt(error: StoreError) -> CredentialCustodyError {
    CredentialCustodyError::Corrupt(error.to_string())
}

// formal: blocked — Tell a used generation apart from a failed write. | MongoDB driver error | The driver names a duplicate key. | credential_custody::a_supplied_credential_is_kept_once_for_its_generation
fn insert_error(error: mongodb::error::Error) -> CredentialCustodyError {
    if cma_kit_mongo::transactions::is_duplicate_key(&error) {
        CredentialCustodyError::Duplicate
    } else {
        unavailable(error)
    }
}

/// A caller may try again only after an unavailable store.
// formal: core — Keep an unavailable store apart from a damaged credential. | cma_types::StoreError and Display | The checked projection preserves the original retry detail; other errors use their original Display. | credential_custody::rules::unavailable_detail
pub fn custody_error(error: StoreError) -> CredentialCustodyError {
    match unavailable_detail(&error) {
        Some(detail) => CredentialCustodyError::Unavailable(detail.to_owned()),
        None => CredentialCustodyError::Corrupt(error.to_string()),
    }
}

// formal: no decision — Allow one credential for each generation of a Sandbox.
pub fn credential_indexes() -> [IndexModel; 1] {
    let name = "sandbox_credentials_generation".to_owned();
    let options = IndexOptions::builder().name(name).unique(true).build();
    [IndexModel::builder()
        .keys(doc! { "sandbox_id": 1, "generation": 1 })
        .options(options)
        .build()]
}

// formal: no decision — Find the waiting revocations of a Sandbox.
pub fn revocation_indexes() -> [IndexModel; 1] {
    let name = "sandbox_credential_revocations_sandbox".to_owned();
    let options = IndexOptions::builder().name(name).build();
    [IndexModel::builder()
        .keys(doc! { "sandbox_id": 1 })
        .options(options)
        .build()]
}
