//! Resolve immutable skill material using the original Ornn request origin.

use std::time::Duration;

use futures_util::{StreamExt as _, TryStreamExt as _};
use layer2_core::profiles::SkillRef;
use layer2_core::sandbox::{ResolvedAgentSkill, Sandbox};
use layer3_adapter::AgentSkill;

use super::authority::{scoped_bearer, OrnnCredentialRead};
use super::http::{bounded_body, classify_status, unavailable_at};
use super::response::{decode_ornn_material, validate_ornn_reply};
use super::{
    admit_ornn_references, invalid, parse_platform_origin, requested_version, skill_detail_url,
    skill_download_url, unavailable, validate_material, AgentSkillResolutionError,
};

pub const LOOKUP_CONCURRENCY: usize = 4;
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
pub const RESOLUTION_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct OrnnTransport {
    http: reqwest::Client,
    request_origin: reqwest::Url,
    locator_origin: reqwest::Url,
}

impl OrnnTransport {
    // formal: blocked — Build the reusable reqwest client with the canonical origin, redirects disabled and the original timeout. | reqwest::ClientBuilder::build | Use the qualified origin for both stored URLs. | agent_skill_transport::canonical_transport_preserves_its_public_locator
    pub fn new(platform_origin: &str) -> Result<Self, String> {
        let origin = parse_platform_origin(platform_origin)?;
        let http = cma_kit_http::outgoing::no_redirect_client()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|_| "agent skill HTTP client is not usable".to_string())?;
        Ok(Self {
            http,
            request_origin: origin.clone(),
            locator_origin: origin,
        })
    }

    // formal: blocked — Send the bounded request with its supplied credential and pass the original provider response to the status, envelope and material rules. | reqwest::RequestBuilder::send | Preserve the original request and response error route. | agent_skill_transport::provider_connection_failure_keeps_request_index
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
        let material = decode_ornn_material(&body, public_only, reference.id.as_str(), index)?;
        validate_ornn_reply(version, &material, index)?;
        Ok(ResolvedAgentSkill {
            source: reference.source,
            id: reference.id.clone(),
            name: Some(material.name),
            version: material.version,
            archive_sha256: material.skill_hash,
        })
    }

    // formal: blocked — The async buffer keeps request order and the deadline encloses credential and HTTP effects. Roster admission happens before either. | futures_util::StreamExt::buffered | Acquire credentials only after the complete roster qualifies. | agent_skill_transport::invalid_roster_returns_before_credential_effects
    pub async fn resolve(
        &self,
        credentials: Option<&dyn OrnnCredentialRead>,
        sandbox: &Sandbox,
        references: &[SkillRef],
    ) -> Result<Vec<ResolvedAgentSkill>, AgentSkillResolutionError> {
        if !admit_ornn_references(references)? {
            return Ok(Vec::new());
        }
        let resolution = async {
            let bearer = scoped_bearer(credentials, sandbox).await?;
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

    // formal: blocked — Render the original selected material with the canonical reqwest locator. | reqwest::Url | Validate the persisted selection before constructing its locator. | agent_skill_transport::canonical_transport_preserves_its_public_locator
    pub fn runtime_skills(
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

#[cfg(feature = "test-support")]
impl OrnnTransport {
    // formal: no decision — Forward the fixture input to the public-material lookup.
    pub async fn resolve_test_public_reference(
        &self,
        index: usize,
        reference: &SkillRef,
        bearer: &str,
    ) -> Result<ResolvedAgentSkill, AgentSkillResolutionError> {
        self.resolve_one(index, reference, Some(bearer), true).await
    }

    // formal: no decision — Carry the HTTP client and both synthetic test origins.
    pub fn with_test_client(
        http: reqwest::Client,
        request_origin: reqwest::Url,
        locator_origin: reqwest::Url,
    ) -> Self {
        Self {
            http,
            request_origin,
            locator_origin,
        }
    }

    // formal: no decision — Borrow the original test publisher's request client and origin.
    pub fn test_request_parts(&self) -> (&reqwest::Client, &reqwest::Url) {
        (&self.http, &self.request_origin)
    }

    // formal: no decision — Install the synthetic peer's request origin.
    pub fn set_test_request_origin(&mut self, origin: reqwest::Url) {
        self.request_origin = origin;
    }

    // formal: no decision — Install the synthesized locator used by the HTTP fixture.
    pub fn set_test_locator_origin(&mut self, origin: reqwest::Url) {
        self.locator_origin = origin;
    }
}
