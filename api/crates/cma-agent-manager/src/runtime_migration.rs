//! File publication adapter for server-owned runtime migration authority.
use layer2_core::sandbox::store::{RuntimeMigrationClearance, SandboxStoreError};
use layer2_core::sandbox::{
    RuntimeActivityVerifier, RuntimeMigrationAuthority, RuntimeMigrationAuthorityEntry,
    RuntimeMigrationBundle, RuntimeMigrationPolicy, MAX_RUNTIME_MIGRATION_BUNDLE_BYTES,
};
use layer2_core::SandboxId;
use std::{path::PathBuf, sync::Arc};
use tokio::io::AsyncReadExt;

use crate::select_migration_entry;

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
}
#[async_trait::async_trait]
impl RuntimeMigrationAuthority for FileRuntimeMigrationAuthority {
    // formal: no decision — Borrow the unchanged policy stored by this authority.
    fn policy(&self) -> &RuntimeMigrationPolicy {
        &self.policy
    }
    // formal: blocked — Read the bounded publication file, resolve the selected observation through the verifier, and apply the policy with the live clock. | migration_authority_reloads_the_bundle_and_validates_the_selected_entry
    async fn resolve(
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
        let mut entries = bundle.entries;
        let (matching, observation) = {
            let candidates: Vec<_> = entries
                .iter()
                .map(|entry| {
                    (
                        entry.identity.sandbox_id.as_str(),
                        entry.observation_reference.as_deref(),
                    )
                })
                .collect();
            let (matching, reference) = select_migration_entry(&candidates, id.as_str())
                .ok_or(SandboxStoreError::Conflict)?;
            let observation = match reference {
                Some(reference) => Some(self.verifier.proof_for(id, reference).await?),
                None => None,
            };
            (matching, observation)
        };
        let mut entry = entries.swap_remove(matching);
        if let Some(proof) = observation {
            entry.observation_reference = None;
            entry.clearance = RuntimeMigrationClearance::Observed {
                proof: Box::new(proof),
            };
        }
        self.policy.validate_entry(
            &entry,
            layer2_core::sandbox::store::runtime_migration_now_ms()?,
        )?;
        Ok(entry)
    }
}
