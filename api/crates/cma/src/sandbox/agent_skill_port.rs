//! Bind the CMA credential controller to the Sandbox Ops Ornn transport.

use std::sync::Arc;
#[cfg(test)]
use std::time::Duration;

#[cfg(test)]
use futures_util::{StreamExt as _, TryStreamExt as _};
use layer2_core::profiles::SkillRef;
#[cfg(test)]
use layer2_core::profiles::SkillSource;
use layer2_core::sandbox::{ResolvedAgentSkill, Sandbox};
use layer3_adapter::AgentSkill;

use super::credential::SandboxCredentialController;
use cma_sandbox_ops::agent_skills::authority::OrnnCredentialRead;
#[cfg(test)]
use cma_sandbox_ops::agent_skills::http::{classify_status, unavailable_at, MAX_RESPONSE_BYTES};
use cma_sandbox_ops::agent_skills::transport::OrnnTransport;
#[cfg(test)]
use cma_sandbox_ops::agent_skills::{
    invalid, skill_detail_url, skill_download_url, unavailable, validate_material, MAX_REFERENCES,
};
pub(crate) use cma_sandbox_ops::agent_skills::{
    validate_skill_selection, AgentSkillResolutionError, AgentSkillResolver,
};

#[cfg(test)]
use cma_sandbox_ops::agent_skills::transport::{
    LOOKUP_CONCURRENCY, REQUEST_TIMEOUT, RESOLUTION_TIMEOUT,
};

#[cfg(test)]
#[path = "agent_skills/empty.rs"]
mod empty;
#[cfg(test)]
#[path = "agent_skills/test_support.rs"]
pub(super) mod test_support;
#[cfg(test)]
#[path = "agent_skills/warmup.rs"]
mod warmup;
#[cfg(test)]
pub(crate) use empty::EmptyAgentSkillResolver;

pub(crate) struct OrnnAgentSkillResolver {
    transport: OrnnTransport,
    credentials: Option<Arc<dyn SandboxCredentialController>>,
    #[cfg(test)]
    warmup_tokens: Option<Arc<dyn super::credential::OwnerTokenSource>>,
}

impl OrnnAgentSkillResolver {
    pub(crate) fn scoped(
        platform_origin: &str,
        credentials: Arc<dyn SandboxCredentialController>,
    ) -> Result<Arc<Self>, String> {
        Self::new(platform_origin, Some(credentials)).map(Arc::new)
    }

    pub(crate) fn anonymous(platform_origin: &str) -> Result<Arc<Self>, String> {
        Self::new(platform_origin, None).map(Arc::new)
    }

    fn new(
        platform_origin: &str,
        credentials: Option<Arc<dyn SandboxCredentialController>>,
    ) -> Result<Self, String> {
        Ok(Self {
            transport: OrnnTransport::new(platform_origin)?,
            credentials,
            #[cfg(test)]
            warmup_tokens: None,
        })
    }
}

#[async_trait::async_trait]
impl AgentSkillResolver for OrnnAgentSkillResolver {
    #[cfg(test)]
    async fn resolve_warm(
        &self,
        owner: &layer2_core::SubjectId,
        references: &[SkillRef],
    ) -> Result<Vec<ResolvedAgentSkill>, AgentSkillResolutionError> {
        self.resolve_public_material(owner, references).await
    }

    #[cfg(test)]
    async fn warm_archives(
        &self,
        owner: &layer2_core::SubjectId,
        material: &[ResolvedAgentSkill],
    ) -> Result<Vec<layer3_adapter::SkillArchive>, AgentSkillResolutionError> {
        self.download_public_material(owner, material).await
    }

    async fn resolve(
        &self,
        sandbox: &Sandbox,
        references: &[SkillRef],
    ) -> Result<Vec<ResolvedAgentSkill>, AgentSkillResolutionError> {
        let credentials = self.credentials.as_deref().map(CredentialRead);
        self.transport
            .resolve(
                credentials
                    .as_ref()
                    .map(|port| port as &dyn OrnnCredentialRead),
                sandbox,
                references,
            )
            .await
    }

    fn runtime_skills(
        &self,
        material: &[ResolvedAgentSkill],
    ) -> Result<Vec<AgentSkill>, AgentSkillResolutionError> {
        self.transport.runtime_skills(material)
    }
}

struct CredentialRead<'a>(&'a dyn SandboxCredentialController);

#[async_trait::async_trait]
impl OrnnCredentialRead for CredentialRead<'_> {
    async fn read_material(
        &self,
        sandbox: &layer2_core::SandboxId,
        generation: u64,
    ) -> Result<Option<super::credential::CredentialMaterial>, super::credential::CredentialError>
    {
        self.0.material(sandbox, generation).await
    }
}

#[cfg(test)]
#[path = "agent_skills_tests.rs"]
mod tests;
