//! Read-only observation custody; never grants native or lifecycle effects.
mod acquisition;
#[cfg(test)]
#[path = "agent_observation/refresh_round_port.rs"]
mod refresh_round;
mod startup;
use super::sandbox_mongo::MongoSandboxStore;
pub(crate) use cma_core_store::agent_observation_lease::custody::{
    ObservationDestination, ObservationDestinationError,
};
#[cfg(test)]
use cma_core_store::agent_observation_lease::{custody as lease, read as read_lease};
use cma_core_store::{
    agent_observation_lease::observer::{
        self, cohort, routing::resolve_destination, ObservationReader, Snapshots,
    },
    agent_output_generation as output_generation,
};
use layer2_core::{
    agent_ownership::{
        bounded, Member, Membership, OwnershipCoordinator, OwnershipError, PROTOCOL_VERSION,
    },
    ids::AgentResponseId,
    resource_access::{ResourceAccessSnapshot, ResourceAccessStore},
    sandbox::{
        agent_observation::*,
        store::{AgentStore, SandboxStoreError},
        Agent, AgentReadError,
    },
    AgentId, SandboxId,
};
use mongodb::{
    bson::{doc, Document},
    Collection,
};
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

pub(crate) const COLLECTION: &str = "agent_read_observers_v1";

pub(crate) struct MongoAgentObservation {
    source: Arc<MongoSandboxStore>,
    leases: Collection<Document>,
    members: Collection<Document>,
    coordinator: Arc<OwnershipCoordinator>,
}

impl ObservationReader for MongoAgentObservation {
    fn confirmed_member(&self) -> bool {
        self.coordinator.is_ready()
    }

    fn instance(&self) -> &str {
        &self.coordinator.instance_id
    }

    fn protocol(&self) -> i64 {
        i64::from(PROTOCOL_VERSION)
    }

    fn owners(&self) -> Collection<Document> {
        let database = &self.source.agents.namespace().db;
        let database = self.source.client.database(database);
        database.collection(super::agent_ownership::OWNERS)
    }

    fn command_rows(&self) -> &Collection<Document> {
        &self.source.agent_commands
    }

    async fn native_owner(&self, id: &AgentId) -> Result<Option<String>, OwnershipError> {
        let owner = bounded(self.coordinator.store.owner(id)).await?;
        Ok(owner.map(|owner| owner.token.instance_id))
    }

    fn preferred_member<'a>(
        parent: &SandboxId,
        membership: &'a Membership,
    ) -> Result<Option<&'a Member>, OwnershipError> {
        crate::agent_manager::shard_router::preferred_member(parent, membership)
    }

    async fn agent(&self, id: &AgentId) -> Result<Option<Agent>, SandboxStoreError> {
        self.source.get_agent(id).await
    }

    async fn snapshots(&self, ids: &[AgentId]) -> Snapshots {
        self.source.agent_observation_snapshots(ids).await
    }
}

impl MongoAgentObservation {
    pub(crate) async fn destination(
        &self,
        id: &AgentId,
        created_at: &str,
    ) -> Result<ObservationDestination, ObservationDestinationError> {
        resolve_destination(self, id, created_at, true).await
    }

    pub(crate) async fn peer_destination(
        &self,
        id: &AgentId,
        created_at: &str,
    ) -> Result<ObservationDestination, ObservationDestinationError> {
        resolve_destination(self, id, created_at, false).await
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
        observer::observed_commands(self, ids).await
    }

    async fn source_generation(&self, agent: &Agent) -> Result<Option<Vec<u8>>, SandboxStoreError> {
        output_generation::read_source(&*self.source, agent).await
    }

    async fn output_generation(&self, agent: &Agent) -> Result<Option<Vec<u8>>, SandboxStoreError> {
        output_generation::read(&*self.source, agent).await
    }

    async fn fresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<Result<ResourceAccessSnapshot, AgentReadError>>, AgentReadError> {
        cohort::fresh_snapshots(self, tokens).await
    }

    async fn refresh(
        &self,
        tokens: &[AgentObservationToken],
    ) -> Result<Vec<AgentObservationRefresh>, AgentReadError> {
        cohort::refresh(self, tokens).await
    }
}

fn unavailable(error: impl std::fmt::Display) -> AgentReadError {
    AgentReadError::Unavailable(format!("read observation: {error}"))
}
