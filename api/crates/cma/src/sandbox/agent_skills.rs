use std::sync::Arc;
use std::time::Duration;

use futures_util::{StreamExt as _, TryStreamExt as _};
use layer2_core::profiles::SkillRef;
#[cfg(test)]
use layer2_core::profiles::SkillSource;
use layer2_core::sandbox::{ResolvedAgentSkill, Sandbox};
use layer3_adapter::AgentSkill;
use serde::Deserialize;

use super::credential::SandboxCredentialController;
use cma_sandbox_ops::agent_skills::authority::{scoped_bearer, OrnnCredentialRead};
use cma_sandbox_ops::agent_skills::http::{bounded_body, classify_status, unavailable_at};
use cma_sandbox_ops::agent_skills::{
    canonical_ornn_version, canonical_sha256, invalid, parse_platform_origin, requested_version,
    safe_skill_name, skill_detail_url, skill_download_url, unavailable, validate_material,
    MAX_REFERENCES,
};
pub(crate) use cma_sandbox_ops::agent_skills::{
    validate_skill_selection, AgentSkillResolutionError, AgentSkillResolver,
};

#[cfg(test)]
use cma_sandbox_ops::agent_skills::http::MAX_RESPONSE_BYTES;
const LOOKUP_CONCURRENCY: usize = 4;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const RESOLUTION_TIMEOUT: Duration = Duration::from_secs(30);

#[cfg(test)]
pub(super) mod test_support;
#[cfg(test)]
mod warmup;

#[cfg(test)]
mod empty;
#[cfg(test)]
pub(crate) use empty::EmptyAgentSkillResolver;

/// Resolves Ornn references through NyxID's service proxy to immutable material.
pub(crate) struct OrnnAgentSkillResolver {
    http: reqwest::Client,
    request_origin: reqwest::Url,
    locator_origin: reqwest::Url,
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
        let origin = parse_platform_origin(platform_origin)?;
        let http = cma_kit_http::outgoing::no_redirect_client()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|_| "agent skill HTTP client is not usable".to_string())?;
        Ok(Self {
            http,
            request_origin: origin.clone(),
            locator_origin: origin,
            credentials,
            #[cfg(test)]
            warmup_tokens: None,
        })
    }

    async fn resolve_one(
        &self,
        index: usize,
        reference: &SkillRef,
        bearer: Option<&str>,
        public_only: bool,
    ) -> Result<ResolvedAgentSkill, AgentSkillResolutionError> {
        let version = requested_version(reference, index)?;
        let url = skill_detail_url(&self.request_origin, reference.id.as_str(), version)
            .map_err(|_| invalid(index, "reference cannot be represented by the Ornn API"))?;
        let mut request = self.http.get(url);
        if let Some(bearer) = bearer {
            request = request.bearer_auth(bearer);
        }
        let response = request
            .send()
            .await
            .map_err(|_| unavailable_at(index, "Ornn request failed"))?;
        classify_status(index, response.status())?;
        let body = bounded_body(response, index).await?;
        let envelope: OrnnEnvelope = serde_json::from_slice(&body)
            .map_err(|_| invalid(index, "Ornn response is not valid JSON"))?;
        if envelope.error.is_some() {
            return Err(invalid(index, "Ornn success response contains an error"));
        }
        let material = envelope
            .data
            .ok_or_else(|| invalid(index, "Ornn success response has no data"))?;
        if public_only && material.is_private != Some(false) {
            return Err(invalid(
                index,
                "only explicitly public skills may be prepared for shared warm environments",
            ));
        }
        if material.guid != reference.id.as_str() {
            return Err(invalid(index, "Ornn response changed the skill identity"));
        }
        if !canonical_ornn_version(&material.version)
            || version.is_some_and(|version| {
                canonical_ornn_version(version) && material.version != version
            })
        {
            return Err(invalid(index, "Ornn response changed the pinned version"));
        }
        if !safe_skill_name(&material.name) {
            return Err(invalid(index, "Ornn response has an invalid skill name"));
        }
        if !canonical_sha256(&material.skill_hash) {
            return Err(invalid(index, "Ornn response has an invalid SHA-256"));
        }
        Ok(ResolvedAgentSkill {
            source: reference.source,
            id: reference.id.clone(),
            name: Some(material.name),
            version: material.version,
            archive_sha256: material.skill_hash,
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
        if references.len() > MAX_REFERENCES {
            return Err(AgentSkillResolutionError::Invalid(format!(
                "a profile may reference at most {MAX_REFERENCES} skills"
            )));
        }
        if references.is_empty() {
            return Ok(Vec::new());
        }
        let mut ids = std::collections::BTreeSet::new();
        for (index, reference) in references.iter().enumerate() {
            requested_version(reference, index)?;
            if !ids.insert(reference.id.as_str()) {
                return Err(invalid(index, "skill id duplicates another home entry"));
            }
        }
        let resolution = async {
            let credentials = self.credentials.as_deref().map(CredentialRead);
            let bearer = scoped_bearer(
                credentials.as_ref().map(|port| port as &dyn OrnnCredentialRead),
                sandbox,
            )
            .await?;
            let bearer = bearer.as_ref().map(|value| value.expose());
            let requests = references
                .iter()
                .enumerate()
                .map(|(index, reference)| self.resolve_one(index, reference, bearer, false))
                .collect::<Vec<_>>();
            futures_util::stream::iter(requests)
                .buffered(LOOKUP_CONCURRENCY)
                .try_collect()
                .await
        };
        tokio::time::timeout(RESOLUTION_TIMEOUT, resolution)
            .await
            .map_err(|_| unavailable("Ornn resolution deadline elapsed"))?
    }

    fn runtime_skills(
        &self,
        material: &[ResolvedAgentSkill],
    ) -> Result<Vec<AgentSkill>, AgentSkillResolutionError> {
        validate_material(material)?;
        material
            .iter()
            .enumerate()
            .map(|(index, skill)| {
                let source_url =
                    skill_download_url(&self.locator_origin, skill.id.as_str(), &skill.version)
                        .map_err(|_| invalid(index, "download locator is not canonical"))?;
                Ok(AgentSkill {
                    id: skill.id.as_str().to_owned(),
                    name: skill.name.clone(),
                    version: Some(skill.version.clone()),
                    archive_sha256: skill.archive_sha256.clone(),
                    source_url: source_url.to_string(),
                })
            })
            .collect()
    }
}

struct CredentialRead<'a>(&'a dyn SandboxCredentialController);

#[async_trait::async_trait]
impl OrnnCredentialRead for CredentialRead<'_> {
    async fn read_material(
        &self,
        sandbox: &layer2_core::SandboxId,
        generation: u64,
    ) -> Result<
        Option<super::credential::CredentialMaterial>,
        super::credential::CredentialError,
    > {
        self.0.material(sandbox, generation).await
    }
}

#[derive(Debug, Deserialize)]
struct OrnnEnvelope {
    data: Option<OrnnMaterial>,
    #[serde(default)]
    error: Option<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
struct OrnnMaterial {
    guid: String,
    name: String,
    version: String,
    #[serde(rename = "skillHash")]
    skill_hash: String,
    #[serde(default, rename = "isPrivate")]
    is_private: Option<bool>,
}

#[cfg(test)]
#[path = "agent_skills_tests.rs"]
mod tests;
