//! Retain and replay the original supplied credential through the custody store.

use crate::credential_material::{CredentialCustodyError, CredentialMaterial};
use crate::credential_provided_rules::{supplied_replay_matches, SuppliedIdentity};
use layer2_core::sandbox::SandboxCredentialSource;
use layer2_core::{CoreError, SandboxId};

#[async_trait::async_trait]
pub trait SuppliedCredentialStore: Send + Sync {
    async fn insert(&self, material: CredentialMaterial) -> Result<(), CredentialCustodyError>;
    async fn get(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialCustodyError>;
}

// formal: blocked — The async store supplies insertion and generation readback. supplied_replay_matches qualifies the durable duplicate before it is accepted. | credential_provided::duplicate_supplied_key_requires_exact_durable_material
pub async fn retain_supplied(
    store: &dyn SuppliedCredentialStore,
    material: CredentialMaterial,
) -> Result<(), CoreError> {
    match store.insert(material.clone()).await {
        Ok(()) => Ok(()),
        Err(CredentialCustodyError::Duplicate) => {
            let existing = store
                .get(&material.sandbox_id, 1)
                .await
                .map_err(|_| custody_unavailable())?
                .ok_or_else(|| {
                    CoreError::RuntimeUnavailable("provided credential custody disappeared".into())
                })?;
            if !supplied_replay_matches(identity(&material), identity(&existing)) {
                return Err(CoreError::InvalidState(
                    "provided credential custody conflicts with this binding".into(),
                ));
            }
            Ok(())
        }
        Err(_) => Err(custody_unavailable()),
    }
}

// formal: blocked — The Layer 2 source and Auth SecretValue expose the original supplied hash and bearer to supplied_replay_matches. | credential_provided::duplicate_supplied_key_requires_exact_durable_material
fn identity(material: &CredentialMaterial) -> SuppliedIdentity<'_> {
    SuppliedIdentity {
        sandbox: material.sandbox_id.as_str(),
        owner: material.owner.as_str(),
        supplied_hash: match &material.source {
            SandboxCredentialSource::Provided { key_sha256 } => Some(key_sha256),
            _ => None,
        },
        grant_fingerprint: &material.authority.grant_fingerprint,
        bearer: material.value.expose(),
    }
}

// formal: no decision — Construct the fixed store refusal
fn custody_unavailable() -> CoreError {
    CoreError::RuntimeUnavailable("provided credential custody is unavailable".into())
}
