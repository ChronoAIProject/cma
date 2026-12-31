//! Agent Manager effects for the Runner's receiver maintenance.

use super::*;
use cma_operation_runner::{
    receiver_maintenance::{
        ReceiverMaintenanceStep, ReceiverRetirementFacts, UnconfirmedRetirementCheck,
        run_receiver_maintenance,
    },
    retirement::{
        InactiveRetirementPort, UnconfirmedRetirementPort,
        cooperative_handoff::{CooperativeHandoffPort, handoff_receiver, maintain_handoffs},
        recover_unconfirmed_retirements, retire_inactive,
    },
};
use layer2_core::{
    AgentId,
    agent_ownership::{Authority, BackgroundHandoffError, OwnershipError, RetirementIntent},
    sandbox::{Agent, store::SandboxStoreError},
};

#[cfg(test)]
// formal: blocked — Project the legacy Agent's work observations to inactive_retirement_eligible. | inactive_receiver_retains_each_kind_of_pending_work
pub(super) fn inactive_receiver(agent: &Agent) -> bool {
    cma_operation_runner::receiver_maintenance::inactive_retirement_eligible(inactive_receiver_facts(agent))
}

// formal: blocked — Borrow the Agent operation lease from the legacy aggregate and project its presence. | inactive_receiver_retains_each_kind_of_pending_work
fn inactive_receiver_facts(agent: &Agent) -> ReceiverRetirementFacts<(), ()> {
    ReceiverRetirementFacts {
        status: agent.status,
        active_turn: agent.conversation.active_turn,
        stop_request: agent.requested_stop_reason.as_ref().map(|_| ()),
        operation: agent.operation_lease().map(|_| ()),
        cleanup_count: agent.work.cleanup_debt.len(),
    }
}

impl AgentManager {
    // formal: blocked — Await the current owned receivers, then run the bounded retire_inactive scan. | retirement::inactive_retirement_preserves_effect_order
    pub(super) async fn retire_inactive(&self) -> Result<(), OwnershipError> {
        let owned = self.coordinator.owned().await;
        retire_inactive(self, &owned, &self.state.retired_cursor).await
    }

    // formal: blocked — Pass the existing coordinator handoff and custody ports to the Runner. | retirement::cancelled_handoff_keeps_the_exact_read_and_error
    pub(super) async fn handoff_receiver(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, BackgroundHandoffError> {
        handoff_receiver(self, authority).await
    }

    // formal: blocked — Apply the maintenance steps through the coordinator, contained receivers, and timing map. | receiver_maintenance_awaits_steps_in_order
    pub(super) async fn maintain_receivers(
        &self,
        candidates: Vec<Arc<Authority>>,
    ) -> Result<(), OwnershipError> {
        use ReceiverMaintenanceStep::*;

        run_receiver_maintenance(
            self.coordinator.contains_failures(),
            (candidates, Vec::new()),
            |(mut candidates, mut completed), step| async move {
                match step {
                    ServiceRetirements => {
                        self.service_retirements(std::mem::take(&mut candidates))
                            .await?;
                    }
                    PollAcquisitions => self.coordinator.poll_acquisitions().await?,
                    RetireInactive => self.retire_inactive().await?,
                    RetryContained => {
                        completed = self.state.contained
                            .retry(&self.coordinator, |authority| async move {
                                self.handoff_receiver(&authority).await
                            })
                            .await?;
                    }
                    ClearCompletedTimings => {
                        for token in std::mem::take(&mut completed) {
                            self.state.containment_times.lock().unwrap().remove(&token);
                        }
                    }
                    RecoverUnconfirmed => {
                        recover_unconfirmed_retirements(self, &self.state.unconfirmed_cursor).await?;
                    }
                    MaintainHandoffs => {
                        maintain_handoffs(self, std::mem::take(&mut candidates)).await?;
                    }
                }
                Ok((candidates, completed))
            },
        )
        .await
    }
}

impl InactiveRetirementPort for AgentManager {
    type Authority = Authority;
    type AgentSnapshot = Agent;
    type ReadError = SandboxStoreError;
    type HandoffError = BackgroundHandoffError;

    // formal: blocked — Prune the timing map under its lock. | retirement::inactive_retirement_preserves_effect_order
    fn retain_timings(&self, owned: &[Arc<Authority>]) {
        self.state.containment_times.lock().unwrap().retain(owned);
    }

    // formal: no decision — Borrow the Agent ID of the exact authority token.
    fn agent_id<'a>(&self, authority: &'a Authority) -> &'a AgentId {
        &authority.token.agent_id
    }

    // formal: blocked — Sample the live receiver cancellation watch. | retirement::inactive_retirement_reads_only_nonretiring_receivers
    fn receiver_cancelled(&self, authority: &Authority) -> bool {
        authority.receiver_cancelled()
    }

    // formal: blocked — Sample the retirement flag only when the driver asks. | retirement::inactive_retirement_reads_only_nonretiring_receivers
    fn is_retiring(&self, authority: &Authority) -> bool {
        authority.is_retiring()
    }

    // formal: blocked — Read the requested Agent through the legacy Store. | retirement::inactive_retirement_preserves_effect_order
    fn read_agent<'a>(
        &'a self,
        id: &'a AgentId,
    ) -> impl std::future::Future<Output = Result<Option<Agent>, SandboxStoreError>> + Send + 'a
    {
        self.store.get_agent(id)
    }

    // formal: blocked — Project the returned Agent's observed pending work and lifecycle status. | inactive_receiver_retains_each_kind_of_pending_work
    fn retirement_facts(&self, agent: &Agent) -> ReceiverRetirementFacts<(), ()> {
        inactive_receiver_facts(agent)
    }

    // formal: blocked — Apply the previously observed inactivity to the current authority under the timing lock. | retirement::inactive_retirement_preserves_effect_order
    fn retirement_due(&self, authority: &Authority, inactive: bool) -> bool {
        self.state.containment_times.lock().unwrap().eligible(
            authority,
            RetirementIntent::Inactive,
            inactive,
            tokio::time::Instant::now,
        )
    }

    // formal: blocked — Detach the exact authority from the live receiver registry. | retirement::inactive_retirement_preserves_effect_order
    fn detach_owner(&self, authority: &Authority) {
        self.registry.detach_owner(&authority.token);
    }

    // formal: blocked — Await the existing handoff for the selected authority. | retirement::inactive_retirement_preserves_effect_order
    async fn handoff(&self, authority: &Arc<Authority>) -> Result<bool, BackgroundHandoffError> {
        self.handoff_receiver(authority).await
    }

    // formal: blocked — Offer the exact failed handoff to the containment registry. | retirement::inactive_retirement_preserves_effect_order
    fn contain_handoff_failure(
        &self,
        authority: &Arc<Authority>,
        error: BackgroundHandoffError,
    ) -> Result<(), OwnershipError> {
        self.state.contained
            .contain("inactive_retirement", authority, error)
    }

    // formal: blocked — Remove timings for the confirmed owner under the existing lock. | retirement::inactive_retirement_preserves_effect_order
    fn clear_timing(&self, authority: &Authority) {
        self.state.containment_times
            .lock()
            .unwrap()
            .remove(&authority.token);
    }
}

impl CooperativeHandoffPort for AgentManager {
    // formal: blocked — Borrow the coordinator's cancelled receiver list under its lock. | retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
    async fn cancelled_receivers(&self) -> Vec<Arc<Authority>> {
        self.coordinator.cancelled_receivers().await
    }

    // formal: blocked — Sample current custody only when the Runner requests it. | retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
    fn owner_is_current(&self, authority: &Authority) -> bool {
        authority.is_current()
    }

    // formal: blocked — Apply the existing timed retirement rule to the selected authority and Store observation. | retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
    fn cooperative_retirement_eligible(
        &self,
        authority: &Authority,
        agent: Option<&Agent>,
    ) -> bool {
        AgentManager::cooperative_retirement_eligible(self, authority, agent)
    }

    // formal: blocked — Await release of the exact displaced lease through the existing Store adapter. | retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
    async fn release_displaced_lease(&self, authority: &Authority, agent: Option<&Agent>) {
        AgentManager::release_displaced_lease(self, authority, agent).await;
    }

    // formal: blocked — Offer the original error and authority to containment under its existing label. | retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
    fn contain_cooperative_handoff(
        &self,
        authority: &Arc<Authority>,
        error: BackgroundHandoffError,
    ) -> Result<(), OwnershipError> {
        self.state.contained.contain("current_handoff", authority, error)
    }

    // formal: blocked — Preserve the legacy ownership error mapping for failed cancelled handoff. | retirement::cooperative_handoff_keeps_cancelled_and_current_paths_separate
    fn handoff_ownership_error(&self, error: BackgroundHandoffError) -> OwnershipError {
        error.into_ownership_error()
    }

    // formal: blocked — Await the current classified coordinator handoff. | retirement::cancelled_handoff_keeps_the_exact_read_and_error
    async fn handoff_background(
        &self,
        authority: &Arc<Authority>,
    ) -> Result<bool, BackgroundHandoffError> {
        self.coordinator
            .handoff_background_classified(authority)
            .await
    }

    // formal: blocked — Run the existing guarded cancellation read. | retirement::cancelled_handoff_keeps_the_exact_read_and_error
    async fn forget_cancelled(&self, authority: &Arc<Authority>) -> Result<bool, OwnershipError> {
        self.coordinator.forget_cancelled(authority).await
    }

    // formal: blocked — Log the same classified cancellation failure at the existing stage. | retirement::cancelled_handoff_keeps_the_exact_read_and_error
    fn log_cancelled_handoff_error(&self, authority: &Authority, error: BackgroundHandoffError) {
        authority.log_receiver_handoff_failure(
            "cancelled_receiver_cleanup",
            &error.into_ownership_error(),
            "Receiver cleanup pending; healthy ownership continues",
        );
    }

    // formal: blocked — Log the exact guarded cancellation-read error. | retirement::cancelled_handoff_keeps_the_exact_read_and_error
    fn log_cancelled_observation_error(&self, authority: &Authority, error: &OwnershipError) {
        authority.log_receiver_handoff_failure(
            "cancelled_owner_observation",
            error,
            "Cancelled ownership retained until durable observation succeeds",
        );
    }
}

impl UnconfirmedRetirementPort for AgentManager {
    // formal: blocked — Read the coordinator's current receiver list under its lock. | retirement::unconfirmed_retirement_keeps_custody_and_handoff_order
    async fn owned_receivers(&self) -> Vec<Arc<Authority>> {
        self.coordinator.owned().await
    }

    // formal: blocked — Sample only the authority or containment observation requested by admit_unconfirmed_retirement. | retirement::unconfirmed_retirement_keeps_custody_and_handoff_order
    fn observe_retirement(&self, authority: &Authority, check: UnconfirmedRetirementCheck) -> bool {
        match check {
            UnconfirmedRetirementCheck::Retiring => authority.is_retiring(),
            UnconfirmedRetirementCheck::Cancelled => authority.receiver_cancelled(),
            UnconfirmedRetirementCheck::Current => authority.is_current(),
            UnconfirmedRetirementCheck::Unpublished => authority.is_unpublished(),
            UnconfirmedRetirementCheck::Contained => self.state.contained.contains(authority),
        }
    }

    // formal: blocked — Await the coordinator's existing custody read and forward its exact result. | retirement::unconfirmed_retirement_keeps_custody_and_handoff_order
    async fn forget_unconfirmed(&self, authority: &Arc<Authority>) -> Result<bool, OwnershipError> {
        self.coordinator
            .forget_unconfirmed_retirement(authority)
            .await
    }

    // formal: blocked — Apply containment with the original label and handoff error. | retirement::unconfirmed_retirement_keeps_custody_and_handoff_order
    fn contain_unconfirmed_handoff(
        &self,
        authority: &Arc<Authority>,
        error: BackgroundHandoffError,
    ) -> Result<(), OwnershipError> {
        self.state.contained
            .contain("unconfirmed_retirement", authority, error)
    }
}

#[cfg(test)]
#[path = "maintenance_tests.rs"]
mod tests;
