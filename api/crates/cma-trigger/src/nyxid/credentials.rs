//! Consult the credential's connection state, not only its routing row.

use tokio::time::Instant;

use layer2_core::trigger_domain::ServiceRequirementState;
use serde::Deserialize;

use crate::rules::{
    nyxid_credential_decision, nyxid_readiness_row, nyxid_readiness_state, NyxidCredentialDecision,
    NyxidCredentialObservation,
};

use super::{
    protocol::{credential_source, malformed, UserServiceCredentialSource},
    response::decode,
    transport::NyxidTransport,
    ServiceConnectionError,
};

#[derive(Deserialize)]
struct Connection {
    id: String,
    slug: String,
    is_active: bool,
    status: String,
    connected: bool,
    #[serde(default)]
    connection_status: Option<String>,
    #[serde(default)]
    credential_source: Option<UserServiceCredentialSource>,
    #[serde(default)]
    node_id: Option<String>,
    #[serde(default)]
    node_status: Option<String>,
    credential_missing: bool,
    #[serde(default)]
    credential_type: Option<String>,
}

impl NyxidTransport<'_> {
    pub async fn credential_requirement(
        &self,
        credential: &str,
        id: &str,
        slug: &str,
        github: bool,
        deadline: Option<Instant>,
    ) -> Result<ServiceRequirementState, ServiceConnectionError> {
        let mut url =
            reqwest::Url::parse(&self.endpoint("/api/v1/keys/")).map_err(|_| malformed())?;
        url.path_segments_mut()
            .map_err(|_| malformed())?
            .pop_if_empty()
            .push(id);
        let response = match self
            .send(self.http.get(url).bearer_auth(credential), true, deadline)
            .await
        {
            Ok(response) => response,
            Err(ServiceConnectionError::NotFound) => return Ok(ServiceRequirementState::Missing),
            Err(error) => return Err(error),
        };
        let connection: Connection = decode(response).await?;
        let observation = NyxidCredentialObservation {
            id: &connection.id,
            slug: &connection.slug,
            source: credential_source(connection.credential_source.as_ref()),
            active: connection.is_active,
            missing: connection.credential_missing,
            connected: connection.connected,
            status: &connection.status,
            connection_status: connection.connection_status.as_deref(),
            node_id: connection.node_id.as_deref(),
            node_status: connection.node_status.as_deref(),
            credential_type: connection.credential_type.as_deref(),
        };
        match nyxid_credential_decision(id, slug, github, observation) {
            NyxidCredentialDecision::ReadGitHub => {}
            decision => return requirement_state(decision),
        }

        // The missing flag cannot detect an existing row without material.
        // The GitHub readiness projection verifies material without using it.
        let response = self
            .send(
                self.http
                    .get(self.endpoint("/api/v1/assistant/readiness"))
                    .bearer_auth(credential),
                false,
                deadline,
            )
            .await?;
        let readiness: Readiness = decode(response).await?;
        let rows: Vec<_> = readiness
            .capabilities
            .iter()
            .map(|row| (row.capability_id.as_str(), row.connection_state.as_str()))
            .collect();
        let state = nyxid_readiness_row(&readiness.revision, slug, &rows).ok_or_else(malformed)?;
        requirement_state(nyxid_readiness_state(state))
    }
}

fn requirement_state(
    decision: NyxidCredentialDecision,
) -> Result<ServiceRequirementState, ServiceConnectionError> {
    match decision {
        NyxidCredentialDecision::Malformed | NyxidCredentialDecision::ReadGitHub => {
            Err(malformed())
        }
        NyxidCredentialDecision::Unknown => Ok(ServiceRequirementState::Unknown),
        NyxidCredentialDecision::Inactive => Ok(ServiceRequirementState::Inactive),
        NyxidCredentialDecision::Missing => Ok(ServiceRequirementState::Missing),
        NyxidCredentialDecision::Satisfied => Ok(ServiceRequirementState::Satisfied),
    }
}

#[derive(Deserialize)]
struct Readiness {
    revision: String,
    capabilities: Vec<Capability>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Capability {
    capability_id: String,
    connection_state: String,
}
