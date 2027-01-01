//! Bind the credential rows and the sealed key queue to the refused mints of Core Store.
use super::*;
use crate::store::account_erasure::retirement_deferral::schedule_late_mint_revocation;
use crate::store::sandbox_credentials::CredentialMaterial;
use cma_auth::auth::keys::valid_provider_key_id;
use cma_core_store::credential_issuance::rejected_mint::{LateKeyQueue, RefusedMint, RefusedMints};

/// The revocation debts that a retiring Sandbox has sealed.
struct SealedKeyQueue(mongodb::Database);

impl LateKeyQueue for SealedKeyQueue {
    // formal: blocked — Queue the key and keep the driver error apart from a refusal. | cross-crate call | The account erasure owns the sealed debts. This function only names its two errors. | store::sandbox_mongo_integration_tests::workspace_lifecycle_tests::authority_tests::credential_tests::late_mint_cleanup::rejected_late_mint_revokes_once_and_leaves_no_active_key
    async fn queue(
        &self,
        issuance: &CredentialIssuance,
        mint: &RefusedMint<'_>,
        session: &mut ClientSession,
    ) -> Result<bool, IssuanceWriteError> {
        schedule_late_mint_revocation(&self.0, session, issuance, mint.key, mint.connection)
            .await
            .map(|debt| debt.is_some())
            .map_err(|error| match error {
                ApplyError::Driver(error) => IssuanceWriteError::Driver(error),
                ApplyError::Domain(error) => IssuanceWriteError::Custody(unavailable(error)),
            })
    }
}

impl MongoSandboxCredentialStore {
    // formal: no decision — Forward the refused credential with the rows of this store.
    pub(crate) async fn prepare_rejected_mint_revocation(
        &self,
        intent: &CredentialIssuance,
        material: &CredentialMaterial,
    ) -> Result<(), CredentialCustodyError> {
        let route = material.github_route.as_ref();
        RefusedMints {
            client: &self.client,
            sandboxes: &self.sandboxes,
            intents: &self.intents,
            credentials: &self.collection,
            valid_key: valid_provider_key_id,
            queue: SealedKeyQueue(self.client.database(&self.intents.namespace().db)),
        }
        .prepare(
            intent,
            &RefusedMint {
                sandbox: &material.sandbox_id,
                owner: &material.owner,
                generation: material.authority.generation,
                managed: material.source.is_managed(),
                key: &material.authority.provider_key_id,
                connection: route.map(|route| route.service_id.as_str()),
            },
        )
        .await
    }
}
