//! Hosted NyxID connect-link creation and refresh evidence for Trigger Launches.

use cma_types::ServiceId;
use layer2_core::trigger_domain::{BrokerHandoff, BrokerHandoffState, ServiceRequirementState};
use url::Url;

use super::{
    protocol::{
        canonical_provider_timestamp, malformed, valid_connect_path, valid_provider_id,
        ConnectLinkResponse, ConnectLinkStatus, ConnectedService, CreateConnectLinkRequest,
        CreateConnectLinkResponse, UserServiceRow,
    },
    response::decode,
    NyxidTransport, ServiceConnectionError,
};

const CONNECT_LINKS_PATH: &str = "/api/v1/connect-links";
const CONNECT_LINK_TTL_SECONDS: u64 = 15 * 60;

/// A nonblank service admitted before resolving the visitor's credential.
pub struct HandoffService<'a>(&'a str);

impl<'a> HandoffService<'a> {
    pub fn new(service: &'a ServiceId) -> Result<Self, ServiceConnectionError> {
        if service.as_str().trim().is_empty() {
            return Err(ServiceConnectionError::Refused);
        }
        Ok(Self(service.as_str()))
    }
}

impl NyxidTransport<'_> {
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

    pub async fn handoff_state(
        &self,
        credential: &str,
        external_id: &str,
        service: &ServiceId,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        let endpoint = self.handoff_endpoint(external_id)?;
        let response = self
            .send(
                self.http.get(endpoint).bearer_auth(credential),
                true,
                None,
            )
            .await?;
        let link: ConnectLinkResponse = decode(response).await?;
        if link.id != external_id || link.service_slug != service.as_str() {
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

    fn handoff_endpoint(&self, external_id: &str) -> Result<Url, ServiceConnectionError> {
        if !valid_provider_id(external_id) {
            return Err(malformed());
        }
        let mut endpoint = Url::parse(&self.endpoint("/api/v1/connect-links/"))
            .map_err(|_| malformed())?;
        endpoint
            .path_segments_mut()
            .map_err(|_| malformed())?
            .pop_if_empty()
            .push(external_id);
        Ok(endpoint)
    }

    async fn completed_state(
        &self,
        credential: &str,
        connected: Option<ConnectedService>,
    ) -> Result<BrokerHandoffState, ServiceConnectionError> {
        let Some(connected) = connected.filter(ConnectedService::is_valid) else {
            return Ok(BrokerHandoffState::Failed);
        };
        let rows = self.user_services(credential, None).await?;
        let mut matches = rows.iter().filter(|row| row.id == connected.id);
        let active = matches
            .next()
            .filter(|row| row.slug == connected.slug)
            .is_some_and(UserServiceRow::is_usable);
        if active && matches.next().is_none() {
            if self
                .credential_requirement(
                    credential,
                    &connected.id,
                    &connected.slug,
                    connected.slug == "api-github",
                    None,
                )
                .await?
                != ServiceRequirementState::Satisfied
            {
                return Ok(BrokerHandoffState::Failed);
            }
            Ok(BrokerHandoffState::Satisfied)
        } else {
            Ok(BrokerHandoffState::Failed)
        }
    }

    fn created_handoff(
        browser_origin: &Url,
        response: CreateConnectLinkResponse,
    ) -> Result<BrokerHandoff, ServiceConnectionError> {
        let hosted_url = Url::parse(&response.connect_url).map_err(|_| malformed())?;
        if !valid_provider_id(&response.id)
            || hosted_url.origin() != browser_origin.origin()
            || !hosted_url.username().is_empty()
            || hosted_url.password().is_some()
            || hosted_url.query().is_some()
            || hosted_url.fragment().is_some()
            || !valid_connect_path(&hosted_url)
        {
            return Err(malformed());
        }
        Ok(BrokerHandoff {
            external_id: response.id,
            hosted_url: hosted_url.to_string(),
            expires_at: canonical_provider_timestamp(&response.expires_at)?,
        })
    }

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
