//! Construct, retain and replay the original supplied credential.

use crate::credential_material::{CredentialCustodyError, CredentialMaterial};
use crate::credential_provided_rules::{
    require_material_input, supplied_insert_route, supplied_readback_route,
    supplied_replay_matches, SuppliedIdentity, SuppliedInsert, SuppliedReadback,
};
use cma_auth::auth::keys::KeyIssuer;
use layer2_core::sandbox::binding::{ProvidedCredential, ProviderBinding};
use layer2_core::sandbox::{SandboxCredentialAuthority, SandboxCredentialSource};
use layer2_core::{CoreError, SandboxId, ServiceId, SubjectId};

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

// formal: core — Refuse a missing environment before validating the key, then use the original binding source. | credential_provided_rules::require_material_input
pub fn binding_material(
    binding: &ProviderBinding,
    credential: &ProvidedCredential,
) -> Result<CredentialMaterial, CoreError> {
    let environment = require_material_input(
        binding.profile.environment.as_ref(),
        "missing binding environment",
    )
    .map_err(|reason| CoreError::InvalidState(reason.into()))?;
    let services = &environment.sandbox.service_scopes;
    let mut material =
        provided_material(&binding.sandbox_id, &binding.owner, services, credential)?;
    material.source = binding.credential_source();
    Ok(material)
}

// formal: core — Preserve key validation and scope digest refusals while building the first supplied generation. | credential_provided_rules::require_material_input
pub fn provided_material(
    sandbox_id: &SandboxId,
    owner: &SubjectId,
    services: &[ServiceId],
    credential: &ProvidedCredential,
) -> Result<CredentialMaterial, CoreError> {
    let supplied = require_material_input(
        KeyIssuer::provided(credential.expose()).ok(),
        "invalid supplied agent key",
    )
    .map_err(|reason| CoreError::InvalidRequest(reason.into()))?;
    let hash = credential.sha256();
    let mut services = services.to_vec();
    services.sort();
    services.dedup();
    let material = CredentialMaterial {
        github_route: None,
        source: SandboxCredentialSource::Provided {
            key_sha256: hash.clone(),
        },
        sandbox_id: sandbox_id.clone(),
        owner: owner.clone(),
        authority: SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: format!("provided-{hash}"),
            provider_state_version: 1,
            issued_at: layer2_core::now_rfc3339(),
            expires_at: String::new(),
            grant_fingerprint: require_material_input(
                layer2_core::profiles::content_digest(&services).ok(),
                "invalid credential service scope",
            )
            .map_err(|reason| CoreError::InvalidRequest(reason.into()))?,
        },
        value: supplied,
    };
    Ok(material)
}
