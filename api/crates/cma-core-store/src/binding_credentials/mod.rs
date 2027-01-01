//! The credentials that people supplied for a binding, kept and removed inside the caller's transaction.

use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority, SandboxCredentialSource};
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::{doc, Document};
use mongodb::{ClientSession, Collection};
use serde::{de::DeserializeOwned, Serialize};

use crate::credential_custody::{
    rules::{sealed_credential, CustodyRow},
    CredentialRow,
};
use crate::retired_credentials::identity::credential_id;
use rules::{
    binding_custody_admitted, credential_comparable, credential_retained, credential_used,
    credentials_forgotten, ComparableCredential, ForgottenRow, RetainedCredential, UsedCredential,
};

#[doc(hidden)]
pub mod rules;

/// Why a supplied credential was not read, kept or removed.
#[derive(Debug)]
pub enum BindingCredentialError {
    /// The stored credential is missing, damaged or belongs to something else.
    Conflict,
    Mongo(mongodb::error::Error),
}

impl From<mongodb::error::Error> for BindingCredentialError {
    // formal: no decision — Keep the original driver error.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Mongo(error)
    }
}

/// An open credential without its secret.
pub struct SuppliedView<'c> {
    pub sandbox: &'c SandboxId,
    pub owner: &'c SubjectId,
    pub source: &'c SandboxCredentialSource,
    pub authority: &'c SandboxCredentialAuthority,
}

/// Seals and opens supplied credentials. Only the vault sees a secret. Core Store reads the clear
/// fields of a row itself, and opens a row only after they were compared.
pub trait SuppliedVault: Sync {
    /// The sealed secret of a stored row.
    type Sealed: Serialize + DeserializeOwned + Send + Sync;
    type Opened: Send + Sync;

    /// Whether a credential is complete, so that it can be sealed.
    fn usable(credential: &Self::Opened) -> bool;

    /// Seal a credential. An incomplete credential cannot be sealed.
    fn seal(&self, credential: &Self::Opened) -> Option<CredentialRow<Self::Sealed>>;

    /// Open a stored credential. A damaged row cannot be opened.
    fn open(&self, row: CredentialRow<Self::Sealed>) -> Option<Self::Opened>;

    fn view(credential: &Self::Opened) -> SuppliedView<'_>;

    fn same_secret(left: &Self::Opened, right: &Self::Opened) -> bool;
}

/// The supplied credentials in the database of one binding.
pub struct BindingCredentials<'a, V: SuppliedVault> {
    pub materials: &'a Collection<CredentialRow<V::Sealed>>,
    pub vault: V,
    /// The database that holds the binding itself.
    pub database: &'a str,
}

impl<V: SuppliedVault> BindingCredentials<'_, V> {
    // formal: core — Refuse another database and, for a write, a credential of the platform. | binding_credentials::rules::binding_custody_admitted
    fn admit(&self, managed: bool) -> Result<(), BindingCredentialError> {
        let namespace = self.materials.namespace();
        if binding_custody_admitted((&namespace.db, self.database), managed) {
            Ok(())
        } else {
            Err(BindingCredentialError::Conflict)
        }
    }

    /// Read the credential that the Sandbox records. Nothing here creates or replaces one.
    // formal: core — Compare the row with the whole recorded authority before its secret is opened. | binding_credentials::rules::credential_used
    pub async fn current(
        &self,
        session: &mut ClientSession,
        sandbox: &Sandbox,
    ) -> Result<V::Opened, BindingCredentialError> {
        self.admit(false)?;
        let recorded = sandbox.credential.current.as_ref();
        let authority = recorded.ok_or(BindingCredentialError::Conflict)?;
        let row = self
            .materials
            .find_one(by_id(&credential_id(&sandbox.id, authority.generation)))
            .session(&mut *session)
            .await?
            .ok_or(BindingCredentialError::Conflict)?;
        let header = header(&row)?;
        if !credential_used(UsedCredential {
            sandboxes: (header.sandbox, sandbox.id.as_str()),
            owners: (header.owner, sandbox.owner.as_str()),
            same_source: *header.source == sandbox.credential.source,
            same_authority: header.authority == *authority,
        }) {
            return Err(BindingCredentialError::Conflict);
        }
        self.open(row)
    }

    /// Keep a credential once. A repeated write finds the same credential.
    // formal: core — Insert the credential, or compare the row that holds its place, then its secret. | binding_credentials::rules::credential_retained
    pub async fn retain(
        &self,
        session: &mut ClientSession,
        credential: &V::Opened,
    ) -> Result<(), BindingCredentialError> {
        let view = V::view(credential);
        self.admit(view.source.is_managed())?;
        if !V::usable(credential) {
            return Err(BindingCredentialError::Conflict);
        }
        let place = by_id(&credential_id(view.sandbox, view.authority.generation));
        let existing = self
            .materials
            .find_one(place)
            .session(&mut *session)
            .await?;
        let Some(existing) = existing else {
            let sealed = self.vault.seal(credential);
            self.materials
                .insert_one(sealed.ok_or(BindingCredentialError::Conflict)?)
                .session(&mut *session)
                .await?;
            return Ok(());
        };
        let header = header(&existing)?;
        if !credential_comparable(ComparableCredential {
            sandboxes: (header.sandbox, view.sandbox.as_str()),
            owners: (header.owner, view.owner.as_str()),
            generations: (header.authority.generation, view.authority.generation),
            fingerprints: (
                &header.authority.grant_fingerprint,
                &view.authority.grant_fingerprint,
            ),
            same_source: header.source == view.source,
        }) {
            return Err(BindingCredentialError::Conflict);
        }
        let existing = self.open(existing)?;
        let stored = V::view(&existing);
        if !credential_retained(RetainedCredential {
            sandboxes: (stored.sandbox.as_str(), view.sandbox.as_str()),
            owners: (stored.owner.as_str(), view.owner.as_str()),
            fingerprints: (
                &stored.authority.grant_fingerprint,
                &view.authority.grant_fingerprint,
            ),
            same_source: stored.source == view.source,
            same_secret: V::same_secret(&existing, credential),
        }) {
            return Err(BindingCredentialError::Conflict);
        }
        Ok(())
    }

    /// Remove every credential of a Sandbox after all of its rows were read and checked. No secret is
    /// opened, so a row whose secret is damaged is removed with the others. The caller holds one
    /// transaction that fences the binding. So the removal finds the rows that the scan has read.
    // formal: core — Read every stored row, and remove them only when all of them may go. | binding_credentials::rules::credentials_forgotten
    pub async fn forget(
        &self,
        session: &mut ClientSession,
        sandbox: &SandboxId,
        owner: &SubjectId,
    ) -> Result<(), BindingCredentialError> {
        self.admit(false)?;
        let place = doc! {"sandbox_id": sandbox.as_str()};
        let mut rows = self
            .materials
            .find(place.clone())
            .session(&mut *session)
            .await?;
        let mut stored = Vec::new();
        // The first driver error and the first refused row end the scan. Only its end is complete.
        let complete = loop {
            let Some(row) = rows.next(&mut *session).await.transpose()? else {
                break true;
            };
            let fits = credentials_forgotten(&[forgotten_row(&row, sandbox, owner)], true);
            stored.push(row);
            if !fits {
                break false;
            }
        };
        let seen: Vec<_> = stored
            .iter()
            .map(|row| forgotten_row(row, sandbox, owner))
            .collect();
        if !credentials_forgotten(&seen, complete) {
            return Err(BindingCredentialError::Conflict);
        }
        self.materials
            .delete_many(place)
            .session(&mut *session)
            .await?;
        Ok(())
    }

    // formal: no decision — Open a compared row. The vault says when a row is damaged.
    fn open(&self, row: CredentialRow<V::Sealed>) -> Result<V::Opened, BindingCredentialError> {
        let opened = self.vault.open(row);
        opened.ok_or(BindingCredentialError::Conflict)
    }
}

/// What a stored row says in clear about its credential.
struct Header<'r> {
    sandbox: &'r str,
    owner: &'r str,
    source: &'r SandboxCredentialSource,
    authority: SandboxCredentialAuthority,
}

/// Read the clear fields of a row. Its sealed secret is not touched.
// formal: core — Refuse a row of another form and a row that does not stand under its own name. | credential_custody::rules::sealed_credential
fn header<S>(row: &CredentialRow<S>) -> Result<Header<'_>, BindingCredentialError> {
    // A generation that is not positive is refused below, whatever name it gives.
    let generation = u64::try_from(row.generation).unwrap_or_default();
    let named = credential_id(&SandboxId(row.sandbox_id.clone()), generation);
    let ids = (row.id.as_str(), named.as_str());
    match sealed_credential(row.document_schema_version, row.generation, ids) {
        CustodyRow::Usable => Ok(Header {
            sandbox: &row.sandbox_id,
            owner: &row.owner,
            source: &row.source,
            authority: SandboxCredentialAuthority {
                generation,
                provider_key_id: row.provider_key_id.clone(),
                provider_state_version: row.provider_state_version,
                issued_at: row.issued_at.clone(),
                expires_at: row.expires_at.clone(),
                grant_fingerprint: row.grant_fingerprint.clone(),
            },
        }),
        CustodyRow::Unsupported | CustodyRow::Renamed => Err(BindingCredentialError::Conflict),
    }
}

// formal: no decision — Put the clear fields of a stored row beside the Sandbox and the owner.
fn forgotten_row<'r, S>(
    row: &'r CredentialRow<S>,
    sandbox: &'r SandboxId,
    owner: &'r SubjectId,
) -> ForgottenRow<'r> {
    ForgottenRow {
        named: header(row).is_ok(),
        sandboxes: (&row.sandbox_id, sandbox.as_str()),
        owners: (&row.owner, owner.as_str()),
        managed: row.source.is_managed(),
    }
}

// formal: no decision — Name one stored credential.
fn by_id(id: &str) -> Document {
    doc! {"_id": id}
}
