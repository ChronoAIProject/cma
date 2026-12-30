use super::*;
use cma_sandbox_ops::credential_provided::{retain_supplied, SuppliedCredentialStore};
use layer2_core::sandbox::binding::{BindingCredentialCustody, ProvidedCredential};
use layer2_core::sandbox::SandboxCredentialSource;
use layer2_core::{CoreError, ServiceId};

#[async_trait::async_trait]
impl BindingCredentialCustody for ManagedSandboxCredentials {
    async fn retain(
        &self,
        sandbox_id: &SandboxId,
        owner: &SubjectId,
        services: &[ServiceId],
        credential: &ProvidedCredential,
    ) -> Result<(), CoreError> {
        let material = Self::provided_material(sandbox_id, owner, services, credential)?;
        retain_supplied(&SuppliedCustody(self.custody.as_ref()), material).await
    }
}

struct SuppliedCustody<'a>(&'a dyn SandboxCredentialCustody);

#[async_trait::async_trait]
impl SuppliedCredentialStore for SuppliedCustody<'_> {
    // formal: no decision — Forward the supplied record unchanged to the existing custody writer
    async fn insert(&self, material: CredentialMaterial) -> Result<(), CredentialCustodyError> {
        self.0.insert(material).await
    }

    // formal: no decision — Forward the original Sandbox ID and generation to the existing custody reader
    async fn get(
        &self,
        sandbox_id: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialCustodyError> {
        self.0.get(sandbox_id, generation).await
    }
}

impl ManagedSandboxCredentials {
    pub(crate) fn binding_material(
        binding: &layer2_core::sandbox::binding::ProviderBinding,
        credential: &ProvidedCredential,
    ) -> Result<CredentialMaterial, CoreError> {
        let services = &binding
            .profile
            .environment
            .as_ref()
            .ok_or_else(|| CoreError::InvalidState("missing binding environment".into()))?
            .sandbox
            .service_scopes;
        let mut material =
            Self::provided_material(&binding.sandbox_id, &binding.owner, services, credential)?;
        material.source = binding.credential_source();
        Ok(material)
    }

    pub(crate) fn provided_material(
        sandbox_id: &SandboxId,
        owner: &SubjectId,
        services: &[ServiceId],
        credential: &ProvidedCredential,
    ) -> Result<CredentialMaterial, CoreError> {
        let supplied = KeyIssuer::provided(credential.expose())
            .map_err(|_| CoreError::InvalidRequest("invalid supplied agent key".into()))?;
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
                grant_fingerprint: layer2_core::profiles::content_digest(&services).map_err(
                    |_| CoreError::InvalidRequest("invalid credential service scope".into()),
                )?,
            },
            value: supplied,
        };
        Ok(material)
    }
}
