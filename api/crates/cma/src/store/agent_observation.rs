//! Read-only observation custody; never grants native or lifecycle effects.
mod acquisition;
#[cfg(test)]
#[path = "agent_observation/refresh_round_port.rs"]
mod refresh_round;
mod startup;
use super::{
    agent_ownership::{MEMBERS, OWNERS},
    sandbox_mongo::MongoSandboxStore,
};
pub(crate) use cma_core_store::agent_observation_lease::custody::{
    ObservationDestination, ObservationDestinationError,
};
#[cfg(test)]
use cma_core_store::agent_observation_lease::{custody as lease, read as read_lease};
use cma_core_store::{
    agent_observation_lease::observer::{
        self,
        cohort::{self, CohortSource},
        routing::{resolve_destination, RoutingSource},
    },
    agent_output_generation as output_generation,
};
use layer2_core::{
    agent_ownership::{bounded, Membership, OwnershipCoordinator, PROTOCOL_VERSION},
    ids::AgentResponseId,
    resource_access::{ResourceAccessSnapshot, ResourceAccessStore},
    sandbox::{
        agent_observation::*,
        store::{AgentStore, SandboxStoreError},
        Agent, AgentReadError,
    },
    AgentId,
};
use mongodb::bson::{doc, Document};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

pub(crate) use cma_core_store::agent_observation_lease::COLLECTION;

pub(crate) struct MongoAgentObservation {
    source: Arc<MongoSandboxStore>,
    #[cfg(test)]
    leases: mongodb::Collection<Document>,
    #[cfg(test)]
    members: mongodb::Collection<Document>,
    coordinator: Arc<OwnershipCoordinator>,
}

/// The steps of a cohort and of a route that this process still owns.
impl MongoAgentObservation {
    fn cohort(&self) -> CohortSource<'_, Self> {
        CohortSource {
            store: self,
            core: self.source.core(),
            instance: &self.coordinator.instance_id,
            protocol: i64::from(PROTOCOL_VERSION),
            members: MEMBERS,
            owners: OWNERS,
            confirmed_member: Self::confirmed,
            snapshots: |own, ids| own.source.agent_observation_snapshots(ids),
        }
    }

    fn routing(&self) -> RoutingSource<'_, Self> {
        RoutingSource {
            acquisition: self.acquisition(),
            confirmed_member: Self::confirmed,
            native_owner: |own, id| {
                Box::pin(async move {
                    let owner = bounded(own.coordinator.store.owner(id)).await?;
                    Ok(owner.map(|owner| owner.token.instance_id))
                })
            },
            agent: |own, id| own.source.get_agent(id),
            preferred_member: crate::agent_manager::shard_router::preferred_member,
        }
    }

    fn confirmed(&self) -> bool {
        self.coordinator.is_ready()
    }
}

impl MongoAgentObservation {
    pub(crate) async fn destination(
        &self,
        id: &AgentId,
        created_at: &str,
    ) -> Result<ObservationDestination, ObservationDestinationError> {
        resolve_destination(&self.routing(), id, created_at, true).await
    }

    pub(crate) async fn peer_destination(
        &self,
        id: &AgentId,
        created_at: &str,
    ) -> Result<ObservationDestination, ObservationDestinationError> {
        resolve_destination(&self.routing(), id, created_at, false).await
    }

    async fn observation_membership(&self) -> Result<Membership, AgentReadError> {
        let membership = bounded(self.coordinator.store.membership())
            .await
            .map_err(unavailable)?;
        membership.require_compatible().map_err(unavailable)?;
        Ok(membership)
    }
}

#[async_trait::async_trait]
impl AgentObservationStore for MongoAgentObservation {
    fn ready(&self) -> bool {
        self.coordinator.is_ready()
    }

    async fn commands(
        &self,
        ids: &[AgentResponseId],
    ) -> Result<Vec<Result<ObservedCommand, AgentReadError>>, AgentReadError> {
        observer::observed_commands(self.source.core(), self.confirmed(), ids).await
    }

    async fn source_generation(&self, agent: &Agent) -> Result<Option<Vec<u8>>, SandboxStoreError> {
        output_generation::read_source(self.source.logs(), agent).await
    }

    async fn output_generation(&self, agent: &Agent) -> Result<Option<Vec<u8>>, SandboxStoreError> {
        output_generation::read(self.source.logs(), agent).await
    }

    async fn fresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<Result<ResourceAccessSnapshot, AgentReadError>>, AgentReadError> {
        cohort::fresh_snapshots(&self.cohort(), tokens).await
    }

    async fn refresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<AgentObservationRefresh>, AgentReadError> {
        cohort::refresh(&self.cohort(), tokens).await
    }
}

fn unavailable(error: impl std::fmt::Display) -> AgentReadError {
    AgentReadError::Unavailable(format!("read observation: {error}"))
}
