//! File publication adapter for server-owned runtime migration authority.
use layer2_core::sandbox::store::{RuntimeActivityProof, RuntimeMigrationClearance, SandboxStoreError};
use layer2_core::sandbox::{
    RuntimeActivityVerifier, RuntimeMigrationAuthority, RuntimeMigrationAuthorityEntry,
    RuntimeMigrationBundle, RuntimeMigrationPolicy, MAX_RUNTIME_MIGRATION_BUNDLE_BYTES,
};
use layer2_core::SandboxId;
use std::{path::PathBuf, sync::Arc};
use tokio::io::AsyncReadExt;

use crate::migration_selection::{
    migration_observation_update, select_migration_record, MigrationObservation, MigrationRecord,
};

pub struct FileRuntimeMigrationAuthority {
    policy: RuntimeMigrationPolicy,
    bundle_path: PathBuf,
    verifier: Arc<RuntimeActivityVerifier>,
}
impl FileRuntimeMigrationAuthority {
    // formal: no decision — Store the supplied policy, publication path and verifier unchanged.
    pub fn new(
        policy: RuntimeMigrationPolicy,
        bundle_path: PathBuf,
        verifier: Arc<RuntimeActivityVerifier>,
    ) -> Self {
        Self {
            policy,
            bundle_path,
            verifier,
        }
    }
    // formal: blocked — Query the live verifier for the supplied Sandbox and reference. | migration_authority_reloads_the_bundle_and_validates_the_selected_entry
    async fn observe<'a>(
        &self,
        id: &'a SandboxId,
        reference: &'a str,
    ) -> Result<MigrationObservation<'a, RuntimeActivityProof>, SandboxStoreError> {
        let proof = self.verifier.proof_for(id, reference).await?;
        Ok(MigrationObservation {
            sandbox: id.as_str(),
            reference,
            proof,
        })
    }
    // formal: core — Select the exact entry and bind any live proof to the same Sandbox and reference. | migration_selection::migration_observation_update
    async fn resolve_entry(
        &self,
        id: &SandboxId,
    ) -> Result<RuntimeMigrationAuthorityEntry, SandboxStoreError> {
        let file = tokio::fs::File::open(&self.bundle_path)
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("runtime migration bundle unavailable".into())
            })?;
        let mut bytes = Vec::new();
        file.take((MAX_RUNTIME_MIGRATION_BUNDLE_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| {
                SandboxStoreError::Unavailable("runtime migration bundle unreadable".into())
            })?;
        let bundle = RuntimeMigrationBundle::parse(&bytes, &self.policy)?;
        let records: Vec<_> = bundle
            .entries
            .iter()
            .map(|entry| MigrationRecord {
                sandbox: entry.identity.sandbox_id.as_str(),
                reference: entry.observation_reference.as_deref(),
                entry,
            })
            .collect();
        let selected = select_migration_record(&records, id.as_str())
            .ok_or(SandboxStoreError::Conflict)?;
        let observation = match selected.reference {
            Some(reference) => Some(
                self.observe(&selected.entry.identity.sandbox_id, reference)
                    .await?,
            ),
            None => None,
        };
        let resolved = migration_observation_update(selected, id.as_str(), observation)
            .ok_or(SandboxStoreError::Conflict)?;
        let mut entry = resolved.entry.clone();
        entry.observation_reference = resolved.reference.map(str::to_owned);
        if let Some(proof) = resolved.proof {
            entry.clearance = RuntimeMigrationClearance::Observed { proof: Box::new(proof) };
        }
        self.policy.validate_entry(
            &entry,
            layer2_core::sandbox::store::runtime_migration_now_ms()?,
        )?;
        Ok(entry)
    }
}

#[async_trait::async_trait]
impl RuntimeMigrationAuthority for FileRuntimeMigrationAuthority {
    // formal: no decision — Borrow the unchanged policy stored by this authority.
    fn policy(&self) -> &RuntimeMigrationPolicy {
        &self.policy
    }

    // formal: blocked — Forward the exact Sandbox ID through the boxed async_trait future to resolve_entry and its migration_observation_update rule. | migration_authority_reloads_the_bundle_and_validates_the_selected_entry
    async fn resolve(
        &self,
        id: &SandboxId,
    ) -> Result<RuntimeMigrationAuthorityEntry, SandboxStoreError> {
        self.resolve_entry(id).await
    }
}
