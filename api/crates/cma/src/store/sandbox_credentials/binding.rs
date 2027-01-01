use super::*;
use crate::store::bindings::BindingTransactionError;
use cma_core_store::binding_credentials::{
    BindingCredentialError, BindingCredentials, SuppliedVault, SuppliedView,
};
use cma_core_store::credential_custody::require_usable;
use layer2_core::{sandbox::binding::ProvidedCredential, CoreError};
use mongodb::ClientSession;

/// The cipher of the store, as far as supplied credentials need it.
pub(in crate::store) struct Supplied<'a>(&'a MongoSandboxCredentialStore);

/// A credential that Core Store passes through. It is not copied, and its `Debug` is one word.
pub(in crate::store) struct Passed<'a>(Held<'a>);

enum Held<'a> {
    Given(&'a CredentialMaterial),
    Opened(Box<CredentialMaterial>),
}

impl<'a> Passed<'a> {
    pub(in crate::store) fn given(material: &'a CredentialMaterial) -> Self {
        Self(Held::Given(material))
    }

    // Only this file reads the credential again.
    fn material(&self) -> &CredentialMaterial {
        match &self.0 {
            Held::Given(material) => material,
            Held::Opened(material) => material,
        }
    }
}

impl std::fmt::Debug for Passed<'_> {
    // formal: no decision — Print one fixed word.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SuppliedCredential(<redacted>)")
    }
}

impl<'a> SuppliedVault for Supplied<'a> {
    type Sealed = CipherEnvelope;
    type Opened = Passed<'a>;

    fn usable(credential: &Passed<'a>) -> bool {
        require_usable::<CustodyCipher<'_>>(&material_parts(credential.material())).is_ok()
    }

    fn seal(&self, credential: &Passed<'a>) -> Option<CredentialDocument> {
        self.0.document(credential.material()).ok()
    }

    fn open(&self, row: CredentialDocument) -> Option<Passed<'a>> {
        let material = self.0.material(row).ok()?;
        Some(Passed(Held::Opened(Box::new(material))))
    }

    fn view<'c>(credential: &'c Passed<'a>) -> SuppliedView<'c> {
        let material = credential.material();
        SuppliedView {
            sandbox: &material.sandbox_id,
            owner: &material.owner,
            source: &material.source,
            authority: &material.authority,
        }
    }

    fn same_secret(left: &Passed<'a>, right: &Passed<'a>) -> bool {
        left.material().value.expose() == right.material().value.expose()
    }
}

impl MongoSandboxCredentialStore {
    pub(in crate::store) fn of_binding<'a>(
        &'a self,
        database: &'a str,
    ) -> BindingCredentials<'a, Supplied<'a>> {
        BindingCredentials {
            materials: &self.collection,
            vault: Supplied(self),
            database,
        }
    }

    /// Preserve driver failures for bounded retry.
    pub(in crate::store) async fn current_binding_credential_transaction(
        &self,
        database: &str,
        sandbox: &layer2_core::sandbox::Sandbox,
        session: &mut ClientSession,
    ) -> Result<ProvidedCredential, BindingTransactionError> {
        let opened = self
            .of_binding(database)
            .current(session, sandbox)
            .await
            .map_err(|error| match error {
                BindingCredentialError::Conflict => BindingTransactionError::Domain(corrupt()),
                BindingCredentialError::Mongo(error) => BindingTransactionError::Driver(error),
            })?;
        ProvidedCredential::new(opened.material().value.expose().to_owned())
            .map_err(|_| BindingTransactionError::Domain(corrupt()))
    }

    pub(crate) async fn retain_binding_material(
        &self,
        database: &str,
        material: &CredentialMaterial,
        session: &mut ClientSession,
    ) -> Result<(), CoreError> {
        let credentials = self.of_binding(database);
        let passed = Passed::given(material);
        credentials.retain(session, &passed).await.map_err(refused)
    }

    pub(crate) async fn forget_binding_material(
        &self,
        database: &str,
        id: &SandboxId,
        owner: &SubjectId,
        session: &mut ClientSession,
    ) -> Result<(), CoreError> {
        let credentials = self.of_binding(database);
        credentials
            .forget(session, id, owner)
            .await
            .map_err(refused)
    }
}

fn refused(error: BindingCredentialError) -> CoreError {
    match error {
        BindingCredentialError::Conflict => corrupt(),
        BindingCredentialError::Mongo(_) => {
            CoreError::RuntimeUnavailable("binding credential store is unavailable".into())
        }
    }
}

fn corrupt() -> CoreError {
    CoreError::InvalidState("binding credential identity conflicts".into())
}
