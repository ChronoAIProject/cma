//! Retain and replay the original supplied credential through the custody store.

use crate::credential_material::{CredentialCustodyError, CredentialMaterial};
use crate::credential_provided_rules::{
    supplied_insert_route, supplied_readback_route, supplied_replay_matches, SuppliedIdentity,
    SuppliedInsert, SuppliedReadback,
};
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

// formal: blocked — Async store effects follow supplied_insert_route and supplied_readback_route. supplied_replay_matches qualifies the durable duplicate before acceptance. | credential_provided::supplied_custody_reads_back_only_a_duplicate
pub async fn retain_supplied(
    store: &dyn SuppliedCredentialStore,
    material: CredentialMaterial,
) -> Result<(), CoreError> {
    match supplied_insert_route(store.insert(material.clone()).await) {
        SuppliedInsert::Stored => Ok(()),
        SuppliedInsert::Unavailable => Err(custody_unavailable()),
        SuppliedInsert::Readback => {
            let result = store.get(&material.sandbox_id, 1).await;
            let existing = match supplied_readback_route(result) {
                SuppliedReadback::Present(existing) => existing,
                SuppliedReadback::Missing => {
                    return Err(CoreError::RuntimeUnavailable(
                        "provided credential custody disappeared".into(),
                    ));
                }
                SuppliedReadback::Unavailable => return Err(custody_unavailable()),
            };
            if !supplied_replay_matches(identity(&material), identity(&existing)) {
                return Err(CoreError::InvalidState(
                    "provided credential custody conflicts with this binding".into(),
                ));
            }
            Ok(())
        }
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
