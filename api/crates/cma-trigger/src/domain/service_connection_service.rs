use std::sync::Arc;

use serde::{Deserialize, Serialize};

use layer2_core::{
    now_rfc3339, seconds_from_rfc3339, Caller, LaunchId, ServiceHandoffId, ServiceId,
};

use super::{
    BrokerHandoffState, LaunchStore, LaunchStoreError, ServiceConnectionBroker,
    ServiceConnectionError, ServiceConnectionHandoff, ServiceConnectionMetadata,
    ServiceConnectionStore,
};

use crate::rules::{
    connection_metadata_rows_valid, handoff_provider_state, handoff_update, has_unmet_requirement,
    locally_expired_handoff, same_handoff_service, valid_launch_connection_text,
    HandoffProviderObservation, HandoffUpdate,
};
const SAVE_ATTEMPTS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateServiceConnection {
    pub service_id: ServiceId,
    pub launch_id: LaunchId,
    pub intent_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ServiceConnectionServiceError {
    #[error("forbidden")]
    Forbidden,
    #[error("service connection was not found")]
    NotFound,
    #[error("service connection request is invalid: {0}")]
    InvalidRequest(String),
    #[error("intent_id is already bound to a different service connection")]
    IntentReused,
    #[error("service connection changed while its state was saved")]
    Conflict,
    #[error("service connection provider is unavailable: {0}")]
    Unavailable(String),
    #[error("service connection data is not usable: {0}")]
    Corrupt(String),
}

impl ServiceConnectionServiceError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Forbidden => "forbidden",
            Self::NotFound => "service_connection_not_found",
            Self::InvalidRequest(_) => "invalid_service_connection",
            Self::IntentReused => "service_connection_intent_reused",
            Self::Conflict => "service_connection_changed",
            Self::Unavailable(_) => "service_connection_unavailable",
            Self::Corrupt(_) => "stored_service_connection_corrupt",
        }
    }
}

pub struct ServiceConnectionService {
    launches: Arc<dyn LaunchStore>,
    handoffs: Arc<dyn ServiceConnectionStore>,
    broker: Arc<dyn ServiceConnectionBroker>,
}

impl ServiceConnectionService {
    // formal: no decision — Store the supplied handoff store, Launch store and connection broker.
    pub fn new<L, B>(store: Arc<L>, broker: Arc<B>) -> Arc<Self>
    where
        L: LaunchStore + ServiceConnectionStore + 'static,
        B: ServiceConnectionBroker + 'static,
    {
        let launches: Arc<dyn LaunchStore> = store.clone();
        let handoffs: Arc<dyn ServiceConnectionStore> = store;
        Arc::new(Self {
            launches,
            handoffs,
            broker,
        })
    }

    // Open proof obligation — Replay existing handoff intent before admitting an unmet Launch connection. Request bounds, same_handoff_service and has_unmet_requirement are verified. Async ServiceConnectionStore intent reads, broker creation and handoff commit still need an ordered effect and payload contract. Boundary: service_connection_cases::creation_replays_before_the_broker_and_validates_the_launch_requirement.
    pub async fn create(
        &self,
        caller: &Caller,
        request: CreateServiceConnection,
    ) -> Result<ServiceConnectionHandoff, ServiceConnectionServiceError> {
        validate_request(&request)?;
        if let Some(existing) = self
            .handoffs
            .handoff_by_intent(&caller.subject, &request.launch_id, &request.intent_id)
            .await
            .map_err(store_error)?
        {
            return replay(existing, &request.service_id);
        }
        let launch = self
            .launches
            .launch(&request.launch_id, &caller.subject)
            .await
            .map_err(store_error)?
            .filter(|launch| !launch.state.is_terminal())
            .ok_or(ServiceConnectionServiceError::NotFound)?;
        let requirements = launch
            .requirements
            .services
            .iter()
            .map(|requirement| (requirement.service.as_str(), requirement.needs_connection()))
            .collect::<Vec<_>>();
        if !has_unmet_requirement(request.service_id.as_str(), &requirements) {
            return Err(ServiceConnectionServiceError::InvalidRequest(
                "service_id is not an unmet Launch requirement".into(),
            ));
        }
        let broker = self
            .broker
            .create_handoff(&caller.subject, &request.service_id, &request.intent_id)
            .await
            .map_err(broker_error)?;
        let now = now_rfc3339();
        let handoff = ServiceConnectionHandoff {
            id: ServiceHandoffId::generate(),
            launch_id: request.launch_id,
            owner: caller.subject.clone(),
            service_id: request.service_id.clone(),
            intent_id: request.intent_id,
            hosted_url: broker.hosted_url,
            expires_at: broker.expires_at,
            state: BrokerHandoffState::Pending,
            created_at: now.clone(),
            updated_at: now,
            external_id: broker.external_id,
            revision: 1,
        };
        handoff
            .validate()
            .map_err(|error| ServiceConnectionServiceError::Corrupt(error.to_string()))?;
        let stored = self
            .handoffs
            .create_handoff(handoff)
            .await
            .map_err(store_error)?;
        replay(stored, &request.service_id)
    }

    // Open proof obligation — Return only valid unique metadata for the owner Launch requirements. Async LaunchStore and broker reads yield opaque records; allowed BTreeSet membership, duplicate rejection and metadata validity still need an exact sequence contract. Boundary: service_connection_cases::metadata_rejects_foreign_duplicate_and_unsafe_broker_rows.
    pub async fn describe_launch_services(
        &self,
        caller: &Caller,
        id: &LaunchId,
    ) -> Result<Vec<ServiceConnectionMetadata>, ServiceConnectionServiceError> {
        let launch = self
            .launches
            .launch(id, &caller.subject)
            .await
            .map_err(store_error)?
            .ok_or(ServiceConnectionServiceError::NotFound)?;
        let services = launch
            .requirements
            .services
            .iter()
            .map(|requirement| requirement.service.clone())
            .collect::<Vec<_>>();
        if services.is_empty() {
            return Ok(Vec::new());
        }
        let metadata = self
            .broker
            .describe_services(&caller.subject, &services)
            .await
            .map_err(broker_error)?;
        let allowed: Vec<_> = services.iter().map(|service| service.as_str()).collect();
        // A single extra row is enough to establish the count refusal.
        let observed: Vec<_> = metadata
            .iter()
            .take(allowed.len().saturating_add(1))
            .map(|item| (item.service.as_str(), item.is_valid()))
            .collect();
        if !connection_metadata_rows_valid(&allowed, &observed) {
            return Err(ServiceConnectionServiceError::Corrupt(
                "service connection metadata was not usable".into(),
            ));
        }
        Ok(metadata)
    }

    // Open proof obligation — Persist at most the permitted terminal handoff observation and respect local expiry. Handoff expiry, update and service identity decisions are verified. The wall clock parser, async broker/state reads and fenced ServiceConnectionStore retry/update sequence still need a full plan contract. Boundary: service_connection_cases::polling_persists_one_terminal_provider_observation_and_hides_ownership.
    pub async fn read_and_refresh(
        &self,
        caller: &Caller,
        id: &ServiceHandoffId,
    ) -> Result<ServiceConnectionHandoff, ServiceConnectionServiceError> {
        let mut handoff = self.owned(id, caller).await?;
        if handoff.state != BrokerHandoffState::Pending {
            return Ok(handoff);
        }
        let now = now_rfc3339();
        let now_seconds = seconds_from_rfc3339(&now)
            .ok_or_else(|| ServiceConnectionServiceError::Corrupt("clock is invalid".into()))?;
        let expires = seconds_from_rfc3339(&handoff.expires_at).ok_or_else(|| {
            ServiceConnectionServiceError::Corrupt("handoff expiry is invalid".into())
        })?;
        let observed = if locally_expired_handoff(now_seconds, expires) {
            BrokerHandoffState::Expired
        } else {
            let observed = match self
                .broker
                .handoff_state(&caller.subject, &handoff.external_id, &handoff.service_id)
                .await
            {
                Ok(state) => HandoffProviderObservation::State(state),
                Err(ServiceConnectionError::NotFound) => HandoffProviderObservation::Missing,
                Err(ServiceConnectionError::Refused) => HandoffProviderObservation::Refused,
                Err(error) => HandoffProviderObservation::Dependency(broker_error(error)),
            };
            handoff_provider_state(observed, BrokerHandoffState::Failed)?
        };
        if observed == BrokerHandoffState::Pending {
            return Ok(handoff);
        }
        for _ in 0..SAVE_ATTEMPTS {
            let expected = handoff.revision;
            let revision = match handoff_update(
                handoff.state == BrokerHandoffState::Pending,
                observed == BrokerHandoffState::Pending,
                expected,
            ) {
                HandoffUpdate::Keep => return Ok(handoff),
                HandoffUpdate::Overflow => {
                    return Err(ServiceConnectionServiceError::Corrupt(
                        "revision overflow".into(),
                    ))
                }
                HandoffUpdate::Save { revision } => revision,
            };
            handoff.state = observed;
            handoff.updated_at = now.clone();
            handoff.revision = revision;
            match self.handoffs.save_handoff(expected, handoff.clone()).await {
                Ok(saved) => return Ok(saved),
                Err(LaunchStoreError::Conflict { .. }) => {
                    handoff = self.owned(id, caller).await?;
                }
                Err(error) => return Err(store_error(error)),
            }
        }
        Err(ServiceConnectionServiceError::Conflict)
    }

    async fn owned(
        &self,
        id: &ServiceHandoffId,
        caller: &Caller,
    ) -> Result<ServiceConnectionHandoff, ServiceConnectionServiceError> {
        self.handoffs
            .handoff(id, &caller.subject)
            .await
            .map_err(store_error)?
            .ok_or(ServiceConnectionServiceError::NotFound)
    }
}

// Convert retained strings to Unicode scalar and byte observations for the checked rule.
fn validate_request(
    request: &CreateServiceConnection,
) -> Result<(), ServiceConnectionServiceError> {
    let service = request.service_id.as_str();
    let service_scalars: Vec<_> = service.chars().take(129).collect();
    let intent_scalars: Vec<_> = request.intent_id.chars().take(257).collect();
    if !valid_launch_connection_text(
        (&service_scalars, service.len()),
        (&intent_scalars, request.intent_id.len()),
        request.launch_id.as_str().as_bytes(),
    ) {
        return Err(ServiceConnectionServiceError::InvalidRequest(
            "service_id, launch_id, or intent_id is invalid".into(),
        ));
    }
    Ok(())
}

fn replay(
    handoff: ServiceConnectionHandoff,
    service: &ServiceId,
) -> Result<ServiceConnectionHandoff, ServiceConnectionServiceError> {
    if same_handoff_service(handoff.service_id.as_str(), service.as_str()) {
        Ok(handoff)
    } else {
        Err(ServiceConnectionServiceError::IntentReused)
    }
}

fn broker_error(error: ServiceConnectionError) -> ServiceConnectionServiceError {
    match error {
        ServiceConnectionError::Malformed(detail) => ServiceConnectionServiceError::Corrupt(detail),
        ServiceConnectionError::Unavailable(detail) => {
            ServiceConnectionServiceError::Unavailable(detail)
        }
        ServiceConnectionError::NotFound | ServiceConnectionError::Refused => {
            ServiceConnectionServiceError::InvalidRequest(error.to_string())
        }
    }
}

fn store_error(error: LaunchStoreError) -> ServiceConnectionServiceError {
    match error {
        LaunchStoreError::NotFound => ServiceConnectionServiceError::NotFound,
        LaunchStoreError::CommandConflict => ServiceConnectionServiceError::IntentReused,
        LaunchStoreError::Conflict { .. } | LaunchStoreError::LeaseHeld => {
            ServiceConnectionServiceError::Conflict
        }
        LaunchStoreError::Unavailable(detail) => ServiceConnectionServiceError::Unavailable(detail),
        LaunchStoreError::Corrupt(detail) => ServiceConnectionServiceError::Corrupt(detail),
        other => ServiceConnectionServiceError::Corrupt(other.to_string()),
    }
}
