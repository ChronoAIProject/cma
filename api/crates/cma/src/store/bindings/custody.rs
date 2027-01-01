//! The application side of binding custody: it checks and builds the supplied key. Core Store owns
//! the transaction and never sees the key.

use super::*;
use crate::sandbox::ManagedSandboxCredentials;
use crate::store::sandbox_credentials::binding::{Passed, Supplied};
use crate::store::sandbox_credentials::MongoSandboxCredentialStore;
use crate::store::sandbox_usage::save::record_saved;
use crate::store::sandboxes::read_sandbox;
use cma_core_store::binding_custody::{fence_binding, BindingCustody, BindingRows};
use layer2_core::sandbox::binding::{BindingCredentialCustody, ProvidedCredential};
use layer2_core::{CoreError, SandboxId, ServiceId, SubjectId};
use mongodb::ClientSession;
use std::sync::Arc;

const ROWS: BindingRows = BindingRows {
    version: DOCUMENT_SCHEMA_VERSION,
    read: read_binding,
    write: binding_document,
    sandbox: read_sandbox,
};

pub(crate) struct MongoBindingCredentials {
    pub(super) store: Arc<MongoSandboxStore>,
    pub(super) custody: Arc<MongoSandboxCredentialStore>,
}

impl MongoBindingCredentials {
    pub(crate) fn new(
        store: Arc<MongoSandboxStore>,
        custody: Arc<MongoSandboxCredentialStore>,
    ) -> Arc<Self> {
        Arc::new(Self { store, custody })
    }

    pub(super) async fn fence(
        &self,
        expected: &ProviderBinding,
        session: &mut ClientSession,
    ) -> Result<(), CoreError> {
        self.fence_transaction(expected, session)
            .await
            .map_err(|error| error.into_core(unavailable))
    }

    /// Preserve transaction abort classification for callers that own retry.
    pub(super) async fn fence_transaction(
        &self,
        expected: &ProviderBinding,
        session: &mut ClientSession,
    ) -> Result<(), BindingTransactionError> {
        fence_binding(&self.store.bindings.records, ROWS, session, expected).await
    }

    fn rows<'a>(&'a self, database: &'a str) -> BindingCustody<'a, Supplied<'a>> {
        BindingCustody {
            client: &self.store.client,
            bindings: &self.store.bindings.records,
            sandboxes: &self.store.sandboxes,
            credentials: self.custody.of_binding(database),
            rows: ROWS,
        }
    }

    fn database(&self) -> String {
        self.store.bindings.records.namespace().db
    }
}

#[async_trait::async_trait]
impl BindingCredentialCustody for MongoBindingCredentials {
    fn validate(&self, credential: &ProvidedCredential) -> Result<(), CoreError> {
        crate::auth::keys::KeyIssuer::provided(credential.expose())
            .map(|_| ())
            .map_err(|_| CoreError::InvalidRequest("invalid supplied agent key".into()))
    }

    async fn retain_binding(
        &self,
        binding: &ProviderBinding,
        credential: &ProvidedCredential,
    ) -> Result<(), CoreError> {
        let keys = self.store.bindings.safety.require_keys();
        keys.map_err(unavailable)?;
        let (database, mut place) = (self.database(), None);
        let held = &mut place;
        let material = move || {
            let slot = held;
            binding.require_credential_admission(credential)?;
            let material = ManagedSandboxCredentials::binding_material(binding, credential)?;
            Ok(Passed::given(slot.insert(material)))
        };
        self.rows(&database).retain(binding, material).await
    }

    async fn rotate_binding(
        &self,
        binding: &ProviderBinding,
        credential: &ProvidedCredential,
    ) -> Result<ProviderBinding, CoreError> {
        let keys = self.store.bindings.safety.require_keys();
        keys.map_err(rotation_unavailable)?;
        let (database, mut place) = (self.database(), None);
        let held = &mut place;
        let material = move |next: &ProviderBinding, generation: Option<u64>| {
            let slot = held;
            let mut material = ManagedSandboxCredentials::binding_material(next, credential)?;
            Ok(generation.map(move |generation| {
                material.authority.generation = generation;
                Passed::given(slot.insert(material))
            }))
        };
        self.rows(&database)
            .rotate(
                binding,
                credential.sha256(),
                material,
                self.store.as_ref(),
                |store, session, sandbox, revision| {
                    Box::pin(record_saved(store, session, sandbox, revision))
                },
            )
            .await
    }

    async fn retry_recovered_binding(
        &self,
        binding: &ProviderBinding,
        credential: &ProvidedCredential,
    ) -> Result<ProviderBinding, CoreError> {
        self.retry_recovered(binding, Some(credential)).await
    }

    async fn recover_binding(
        &self,
        binding: &ProviderBinding,
    ) -> Result<ProviderBinding, CoreError> {
        self.retry_recovered(binding, None).await
    }

    async fn prepare_retired_binding(
        &self,
        intent: &layer2_core::sandbox::binding::BindingPreparationIntent,
        credential: &ProvidedCredential,
    ) -> Result<layer2_core::sandbox::binding::BindingPreparationReceipt, CoreError> {
        self.prepare_retired(intent, credential).await
    }

    async fn forget_binding(
        &self,
        binding: &ProviderBinding,
        id: &SandboxId,
    ) -> Result<(), CoreError> {
        let database = self.database();
        self.rows(&database).remove(binding, id).await
    }

    async fn retain(
        &self,
        _: &SandboxId,
        _: &SubjectId,
        _: &[ServiceId],
        _: &ProvidedCredential,
    ) -> Result<(), CoreError> {
        Err(CoreError::InvalidState(
            "binding credential admission requires its reservation".into(),
        ))
    }
}

fn unavailable(_: impl std::fmt::Display) -> CoreError {
    CoreError::RuntimeUnavailable("binding credential custody is unavailable".into())
}

fn rotation_unavailable(_: impl std::fmt::Display) -> CoreError {
    CoreError::RuntimeUnavailable("binding credential rotation unavailable".into())
}
