//! Hosted NyxID connect-link creation and refresh evidence for Trigger Launches.

use cma_types::ServiceId;
use layer2_core::trigger_domain::{BrokerHandoff, BrokerHandoffState, ServiceRequirementState};
use url::Url;

use crate::rules::launch_nonblank;

use super::handoff_rules::{
    nyxid_handoff_binding, nyxid_handoff_completion_row, nyxid_handoff_needs_readiness,
    nyxid_handoff_url_allowed,
};

use super::{
    protocol::{
        canonical_provider_timestamp, malformed, valid_connect_path, valid_provider_id,
        ConnectLinkResponse, ConnectLinkStatus, ConnectedService, CreateConnectLinkRequest,
        CreateConnectLinkResponse,
    },
    response::decode,
    NyxidTransport, ServiceConnectionError,
};

const CONNECT_LINKS_PATH: &str = "/api/v1/connect-links";
const CONNECT_LINK_TTL_SECONDS: u64 = 15 * 60;

/// A nonblank service admitted before resolving the visitor's credential.
pub struct HandoffService<'a>(&'a str);

impl<'a> HandoffService<'a> {
    // formal: blocked — Project ServiceId text through str::chars for launch_nonblank | handoff_service_admits_exact_nonblank_text
    pub fn new(service: &'a ServiceId) -> Result<Self, ServiceConnectionError> {
        let characters: Vec<_> = service.as_str().chars().collect();
        if !launch_nonblank(&characters) {
            return Err(ServiceConnectionError::Refused);
        }
        Ok(Self(service.as_str()))
    }
}

impl NyxidTransport<'_> {
    /// Create a provider link with the selected owner's credential and canonical origins.
    // formal: blocked — reqwest POST and response decoding | nyxid_handoff_url_allowed and launch_nonblank | handoff_create_pins_request_and_hosted_url_validation
    pub async fn create_handoff(
        &self,
        credential: &str,
        service: HandoffService<'_>,
        browser_origin: &Url,
        callback_origin: Option<&Url>,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        let response = self
            .send(
                self.http
                    .post(self.endpoint(CONNECT_LINKS_PATH))
                    .bearer_auth(credential)
                    .json(&CreateConnectLinkRequest {
                        service_slug: service.0,
                        expires_in: CONNECT_LINK_TTL_SECONDS,
                        callback_url: Self::callback_url(callback_origin),
                    }),
                false,
                None,
            )
            .await?;
        Self::created_handoff(browser_origin, decode(response).await?)
    }

    /// Refresh the evidence for one exact provider link and service.
    // formal: blocked — reqwest GET and awaited completion evidence | nyxid_handoff_binding and nyxid_timestamp_usable | handoff_refresh_binds_identity_and_timestamp_before_completion_effects
    pub async fn handoff_state(
        &self,
        credential: &str,
        external_id: &str,
        service: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        let endpoint = self.handoff_endpoint(external_id)?;
        let response = self
            .send(self.http.get(endpoint).bearer_auth(credential), true, None)
            .await?;
        let link: ConnectLinkResponse = decode(response).await?;
        if !nyxid_handoff_binding(
            (external_id, service.as_str()),
            (&link.id, &link.service_slug),
        ) {
            return Err(malformed());
        }
        canonical_provider_timestamp(&link.expires_at)?;
        match link.status {
            ConnectLinkStatus::Pending => Ok(BrokerHandoffState::Pending),
            ConnectLinkStatus::Expired => Ok(BrokerHandoffState::Expired),
            ConnectLinkStatus::Cancelled => Ok(BrokerHandoffState::Cancelled),
            ConnectLinkStatus::Completed => {
                self.completed_state(credential, link.connected_service)
                    .await
            }
        }
    }

    // formal: blocked — Url::parse and path_segments_mut | nyxid_valid_provider_id | handoff_refresh_encodes_id_as_one_segment_and_preserves_not_found
    fn handoff_endpoint(&self, external_id: &str) -> Result<Url, ServiceConnectionError> {
        if !valid_provider_id(external_id) {
            return Err(malformed());
        }
        let mut endpoint = Url::parse(&format!("{}/", self.endpoint(CONNECT_LINKS_PATH)))
            .map_err(|_| malformed())?;
        endpoint
            .path_segments_mut()
            .map_err(|_| malformed())?
            .pop_if_empty()
            .push(external_id);
        Ok(endpoint)
    }

    // formal: blocked — Awaited reqwest owner listing and credential/readiness | nyxid_connected_service_valid, nyxid_handoff_completion_row, and nyxid_handoff_needs_readiness | handoff_completion_requires_unique_usable_evidence_before_credential_reads
    async fn completed_state(
        &self,
        credential: &str,
        connected: Option<ConnectedService>,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        let Some(connected) = connected.filter(ConnectedService::is_valid) else {
            return Ok(BrokerHandoffState::Failed);
        };
        let rows = self.user_services(credential, None).await?;
        let observed: Vec<_> = rows
            .iter()
            .map(|row| (row.id.as_str(), row.slug.as_str(), row.is_usable()))
            .collect();
        if !nyxid_handoff_completion_row(&connected.id, &connected.slug, &observed) {
            return Ok(BrokerHandoffState::Failed);
        }
        match self
            .credential_requirement(
                credential,
                &connected.id,
                &connected.slug,
                nyxid_handoff_needs_readiness(&connected.slug),
                None,
            )
            .await?
        {
            ServiceRequirementState::Satisfied => Ok(BrokerHandoffState::Satisfied),
            _ => Ok(BrokerHandoffState::Failed),
        }
    }

    // formal: blocked — Url::parse and Origin equality | nyxid_handoff_url_allowed and nyxid_valid_connect_segments | handoff_create_pins_request_and_hosted_url_validation
    fn created_handoff(
        browser_origin: &Url,
        response: CreateConnectLinkResponse,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        let hosted_url = Url::parse(&response.connect_url).map_err(|_| malformed())?;
        if !nyxid_handoff_url_allowed(
            valid_provider_id(&response.id),
            hosted_url.origin() == browser_origin.origin(),
            hosted_url.username(),
            hosted_url.password().is_some(),
            hosted_url.query().is_some(),
            hosted_url.fragment().is_some(),
            valid_connect_path(&hosted_url),
        ) {
            return Err(malformed());
        }
        Ok(BrokerHandoff {
            external_id: response.id,
            hosted_url: hosted_url.to_string(),
            expires_at: canonical_provider_timestamp(&response.expires_at)?,
        })
    }

    // formal: no decision — Project the optional canonical origin onto the fixed callback path.
    fn callback_url(callback_origin: Option<&Url>) -> Option<String> {
        let mut origin = callback_origin?.clone();
        origin.set_path("/connection-return");
        origin.set_query(None);
        // NyxID matches this URI against the OAuth client's registered redirects
        // exactly. Per-attempt query parameters would make every handoff invalid.
        // This page is inert: the authenticated target and durable owner workflow
        // keep the intent, and independently verified requirements release work.
        Some(origin.to_string())
    }
}
