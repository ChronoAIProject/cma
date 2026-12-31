//! Read only the credential already admitted for this Sandbox's Ornn reach.

use cma_auth::SecretValue;
use layer2_core::{sandbox::Sandbox, SandboxId};

use crate::credential_material::{
    credential_authority_identity, CredentialError, CredentialMaterial,
};

use super::authority_rules::{
    ornn_credential_admission, ornn_credential_material, Admission, Custody,
};
use super::{invalid, unavailable, AgentSkillResolutionError};

#[async_trait::async_trait]
pub trait OrnnCredentialRead: Sync {
    async fn read_material(
        &self,
        sandbox: &SandboxId,
        generation: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialError>;
}

// formal: blocked — Project the validated Sandbox and read its original delivered generation. The Ornn admission and material rules qualify the reach and exact returned authority. | agent_skill_authority::scoped_credential_read_preserves_generation_and_precedence
pub async fn scoped_bearer(
    credentials: Option<&dyn OrnnCredentialRead>,
    sandbox: &Sandbox,
) -> Result<Option<SecretValue>, AgentSkillResolutionError> {
    let Some(credentials) = credentials else {
        return Ok(None);
    };
    const INVALID_SCOPE: &str = "sandbox has no valid admitted Ornn credential scope";
    if sandbox.validate().is_err() {
        return Err(invalid(0, INVALID_SCOPE));
    }
    let reaches = sandbox.credential.effective_reaches();
    let services: Vec<_> = reaches.iter().map(|service| service.as_str()).collect();
    let current = sandbox
        .credential
        .current
        .as_ref()
        .map(credential_authority_identity);
    let admitted = match ornn_credential_admission(sandbox.credential.delivered, &services, current)
    {
        Admission::InvalidScope => return Err(invalid(0, INVALID_SCOPE)),
        Admission::MissingAuthority => {
            return Err(invalid(0, "sandbox credential authority is missing"));
        }
        Admission::Read(admitted) => admitted,
    };

    let material = credentials
        .read_material(&sandbox.id, admitted.generation)
        .await
        .map_err(|error| match error {
            CredentialError::Unavailable(_) => {
                unavailable("sandbox credential custody is unavailable")
            }
            _ => invalid(0, "sandbox credential custody was refused"),
        })?
        .ok_or_else(|| unavailable("sandbox credential material is unavailable"))?;
    if !ornn_credential_material(
        Custody {
            sandbox: material.sandbox_id.as_str(),
            owner: material.owner.as_str(),
            authority: credential_authority_identity(&material.authority),
        },
        Custody {
            sandbox: sandbox.id.as_str(),
            owner: sandbox.owner.as_str(),
            authority: admitted,
        },
        material.value.expose().trim(),
    ) {
        return Err(invalid(
            0,
            "sandbox credential material changed admitted authority",
        ));
    }
    Ok(Some(material.value))
}
