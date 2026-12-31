//! Give the read custody of the core store the rows and the write admission of this process.
use super::*;
use crate::store::{
    agent_ownership::{
        admission::{store_deadline, AdmittedOpenError},
        member_from,
    },
    agents::read_agent,
    member_write_diagnostics::MemberWrite,
    transaction_terminal::{AdmittedTransaction, GuardedSession},
};
use cma_core_store::agent_observation_lease::acquisition::{
    acquire, ObservationClaim, ObservationSource,
};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::{Member, OwnershipError},
    sandbox::{store::SandboxStoreError, Agent},
};
use mongodb::{error::Error as DriverError, results::UpdateResult};

#[cfg(test)]
#[path = "acquisition_tests.rs"]
mod tests;

impl ObservationSource for MongoAgentObservation {
    fn leases(&self) -> &Collection<Document> {
        &self.leases
    }

    fn members(&self) -> &Collection<Document> {
        &self.members
    }

    fn agents(&self) -> &Collection<Document> {
        &self.source.agents
    }

    fn read_agent(row: &Document) -> Result<Agent, SandboxStoreError> {
        read_agent(row)
    }

    fn read_member(row: &Document) -> Result<Member, OwnershipError> {
        member_from(row)
    }

    async fn membership(&self) -> Result<Membership, AgentReadError> {
        self.observation_membership().await
    }

    async fn open(
        &self,
        members: &[&str],
        until: Instant,
    ) -> Result<(GuardedSession, Option<AdmittedTransaction>), AgentReadError> {
        self.source
            .open_admitted_session_for_members(members, until, "observation_acquire")
            .await
            .map_err(|error| match error {
                AdmittedOpenError::Timeout => unavailable("observation acquisition contention"),
                AdmittedOpenError::Driver(error) => unavailable(error),
            })
    }

    fn observe_member_write<'a>(
        &self,
        operation: &'static str,
        member: &str,
        session: &Document,
        write: BoxFuture<'a, Result<UpdateResult, DriverError>>,
    ) -> BoxFuture<'a, Result<UpdateResult, DriverError>> {
        let trace = MemberWrite::start(operation, member, None, None, Some(session));
        Box::pin(trace.observe(write))
    }
}

impl MongoAgentObservation {
    pub(super) async fn acquire(
        &self,
        id: &AgentId,
        created_at: &str,
        instance: &str,
        replace: Option<&AgentObservationToken>,
    ) -> Result<Document, ObservationDestinationError> {
        let claim = ObservationClaim {
            id,
            created_at,
            instance,
            replace,
        };
        acquire(self, claim, store_deadline()).await
    }

    #[cfg(test)]
    async fn acquire_in_session(
        &self,
        id: &AgentId,
        created_at: &str,
        instance: &str,
        replace: Option<&AgentObservationToken>,
        session: &mut mongodb::ClientSession,
    ) -> Result<Document, cma_core_store::agent_observation_lease::acquisition::AcquisitionError>
    {
        let claim = ObservationClaim {
            id,
            created_at,
            instance,
            replace,
        };
        cma_core_store::agent_observation_lease::acquisition::acquire_in_session(
            self, claim, session,
        )
        .await
    }
}
