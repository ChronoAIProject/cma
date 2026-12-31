use super::*;
use cma_operation_runner::containment::{
    cooperative_eligibility, service_retirements, ContainmentRetirementPort,
};
use cma_operation_runner::receiver::displaced_lease_owned_by;
use layer2_core::{
    agent_ownership::{Authority, OwnershipError},
    sandbox::{store::AgentWorkerStore as _, Agent},
};
use std::future::Future;

#[cfg(test)]
#[path = "containment/mongo_tests.rs"]
mod mongo_tests;

impl AgentManager {
    // formal: core — Project the Agent's active turn and keep the original owner and clock samples. | receiver::cooperative_retirement_eligible
    pub(super) fn cooperative_retirement_eligible(
        &self,
        authority: &Authority,
        agent: Option<&Agent>,
    ) -> bool {
        cooperative_eligibility(
            &self.state.containment_times,
            authority,
            agent.map(|agent| agent.conversation.active_turn),
        )
    }

    // formal: blocked — Read the legacy lease and submit its MongoDB release only after the runner confirms the owner. | receiver::displaced_lease_owned_by
    pub(super) async fn release_displaced_lease(
        &self,
        authority: &Authority,
        agent: Option<&Agent>,
    ) {
        let (Some(store), Some(lease)) = (
            self.mongo_store.as_ref(),
            agent.and_then(|agent| agent.operation_lease()),
        ) else {
            return;
        };
        if !displaced_lease_owned_by(&lease.owner_member, &authority.token.instance_id) {
            return;
        }
        if let Err(error) = store
            .release_displaced_agent_operation_lease(&authority.token.agent_id, lease)
            .await
        {
            tracing::warn!(
                agent_id = %authority.token.agent_id,
                op_id = %lease.op_id,
                error = %error,
                "Failed to release displaced Agent operation lease during cooperative handoff"
            );
        }
    }

    // formal: core — Forward the recorded hints, coordinator and cursor to the retirement service. | containment::retirement_start
    pub(super) async fn service_retirements(
        &self,
        hints: Vec<Arc<Authority>>,
    ) -> Result<(), OwnershipError> {
        service_retirements(self, &self.coordinator, &self.state.retired_cursor, hints).await
    }
}

impl ContainmentRetirementPort for AgentManager {
    // formal: core — Use the same cooperative observation and timing entry point. | receiver::cooperative_retirement_eligible
    fn cooperative_eligible(&self, authority: &Authority, agent: Option<&Agent>) -> bool {
        self.cooperative_retirement_eligible(authority, agent)
    }

    // formal: core — Apply the proved displaced-owner gate before the existing Store call. | receiver::displaced_lease_owned_by
    fn release_displaced(
        &self,
        authority: &Authority,
        agent: Option<&Agent>,
    ) -> impl Future<Output = ()> + Send {
        self.release_displaced_lease(authority, agent)
    }
}
