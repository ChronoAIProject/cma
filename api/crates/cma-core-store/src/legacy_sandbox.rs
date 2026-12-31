//! Credential provenance for an ordinary Sandbox.
use layer2_core::{
    sandbox::{store::SandboxStoreError, Sandbox},
    SandboxId,
};
use mongodb::bson::{doc, Document};

use crate::{channel_storage_retention, CoreStore};

pub mod rules;

// formal: core — Read the exact credential keys, including present null values. | BSON Document | legacy_sandbox::rules::ordinary
pub fn ordinary_credential_row(
    requested: &SandboxId,
    stored: &SandboxId,
    document: &Document,
) -> bool {
    rules::ordinary(
        requested.as_str(),
        stored.as_str(),
        rules::CredentialMarkers {
            renewal: document.contains_key("channel_renewal"),
            lifecycle: document.contains_key("channel_lifecycle_credential"),
            mint: document.contains_key("channel_mint_reconciliation"),
        },
    )
}

// formal: core — Project the original Sandbox key into the MongoDB BSON filter. | legacy_sandbox::rules::ordinary_sandbox_lookup
pub fn ordinary_sandbox_filter(sandbox_id: &SandboxId) -> Document {
    let (field, id) = rules::ordinary_sandbox_lookup(sandbox_id.as_str());
    doc! { (field): id }
}

impl CoreStore {
    // formal: blocked — MongoDB and BSON decode the optional original row, then the proven credential and retained-allocation gates decide admission. | legacy_sandbox::rules::ordinary_sandbox_lookup | legacy_sandbox::rules::ordinary | channel_storage_retention::rules::allocation_lookup | legacy_sandbox::rules::ordinary_retention_result
    pub async fn ordinary_sandbox_credentials(
        &self,
        sandbox_id: &SandboxId,
        decode: impl FnOnce(&Document) -> Result<Sandbox, SandboxStoreError> + Send,
    ) -> bool {
        let Ok(Some(document)) = self
            .sandboxes()
            .find_one(ordinary_sandbox_filter(sandbox_id))
            .await
        else {
            return false;
        };
        let Ok(sandbox) = decode(&document) else {
            return false;
        };
        if !ordinary_credential_row(sandbox_id, &sandbox.id, &document) {
            return false;
        }
        // Retained Channel evidence can require the original authority even
        // when the Sandbox row has none of the credential markers.
        let retention = channel_storage_retention::required_with_allocations(
            || self.majority_bridge_allocations(),
            sandbox_id.as_str(),
            Some(&document),
            None,
        )
        .await;
        rules::ordinary_retention_result(&retention)
    }
}
