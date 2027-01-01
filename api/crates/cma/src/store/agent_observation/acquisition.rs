//! Give the read custody of the core store the members and the write admission of this process.
use super::*;
use crate::store::{
    agent_ownership::{admission::AdmittedOpenError, member_from},
    agents::read_agent,
    member_write_diagnostics::MemberWrite,
    transaction_terminal::{AdmittedTransaction, GuardedSession},
};
#[cfg(test)]
use cma_core_store::agent_observation_lease::acquisition::ObservationClaim;
use cma_core_store::agent_observation_lease::acquisition::{
    AcquisitionSource, MemberWrite as RowWrite,
};
use futures_util::future::BoxFuture;

#[cfg(test)]
#[path = "acquisition_tests.rs"]
mod tests;

impl MongoAgentObservation {
    pub(super) fn acquisition(&self) -> AcquisitionSource<'_, Self> {
        AcquisitionSource {
            store: self,
            core: self.source.core(),
            members: MEMBERS,
            read_agent,
            read_member: member_from,
            membership: |own| Box::pin(own.observation_membership()),
            open,
            observe_member_write,
        }
    }
}

fn open<'a>(
    own: &'a MongoAgentObservation,
    members: &'a [&'a str],
    until: Instant,
) -> BoxFuture<'a, Result<(GuardedSession, Option<AdmittedTransaction>), AgentReadError>> {
    Box::pin(async move {
        own.source
            .open_admitted_session_for_members(members, until, "observation_acquire")
            .await
            .map_err(|error| match error {
                AdmittedOpenError::Timeout => unavailable("observation acquisition contention"),
                AdmittedOpenError::Driver(error) => unavailable(error),
            })
    })
}

fn observe_member_write<'a>(
    _: &MongoAgentObservation,
    operation: &'static str,
    member: &str,
    session: &Document,
    write: RowWrite<'a>,
) -> RowWrite<'a> {
    let trace = MemberWrite::start(operation, member, None, None, Some(session));
    Box::pin(trace.observe(write))
}

#[cfg(test)]
impl MongoAgentObservation {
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
            &self.acquisition(),
            claim,
            session,
        )
        .await
    }
}
