use super::*;
use cma_operation_runner::configuration::manager_drain_lifecycle;
use cma_operation_runner::contained_drain::{
    drain_with_membership, join_supervisor, DrainMembership, DrainState, DrainSupervisor,
};

impl AgentManager {
    // formal: core — Pass the original live membership and cause to Runner. | contained_drain::contained_drain_confirmation
    pub(crate) async fn drain_contained(
        &self,
        cause: DrainCause,
        process_until: Instant,
    ) -> Result<(), String> {
        self.drain_with_membership(process_until, DrainMembership::Live(cause))
            .await
    }

    // formal: core — Runner first confirms durable expiry, then uses the same episode. | contained_drain::contained_drain_confirmation
    pub(crate) async fn drain_after_membership_expiry(&self, until: Instant) -> Result<(), String> {
        self.drain_with_membership(until, DrainMembership::Expired).await
    }

    // formal: core — Provide the original lifecycle lookup, clock sample and detach callbacks. | contained_drain::contained_drain_confirmation
    async fn drain_with_membership(
        &self,
        process_until: Instant,
        membership: DrainMembership,
    ) -> Result<(), String> {
        drain_with_membership(
            DrainState {
                coordinator: &self.coordinator,
                episode: &self.state.drain_episode,
                supervisor: self.drain_supervisor(),
            },
            process_until,
            membership,
            || self.stop_admission(),
            |until| async move {
                drain_manager_lifecycle(
                    self.state.lifecycle.get(),
                    until,
                    Instant::now,
                    |lifecycle, budget| async move {
                        lifecycle.drain(budget).await.map_err(|_| {
                            "Agent Manager local lifecycle drain was not confirmed".into()
                        })
                    },
                )
                .await
            },
            |until| self.drain_inner(until),
            |token| self.registry.detach_owner(token),
        )
        .await
    }

    // formal: core — Join the retained supervisor before draining local lifecycle work. | contained_drain::supervisor_exit
    pub(crate) async fn join_recovering_supervisor(&self, until: Instant) -> Result<(), String> {
        join_supervisor(self.drain_supervisor(), until, true, || self.failed_by_expiry()).await?;
        // The coordinator retains admitted writes until quiesce_drain after
        // membership expiry is confirmed. Aborting here loses late receipts.
        manager_drain_lifecycle(self.state.lifecycle.get())?
            .drain(until.saturating_duration_since(Instant::now()))
            .await
            .map_err(|_| "Agent Manager local lifecycle drain was not confirmed".into())
    }

    // formal: no decision — Borrow the existing task lock and retained outcome together.
    fn drain_supervisor(&self) -> DrainSupervisor<'_> {
        DrainSupervisor {
            task: &self.state.supervisor,
            outcome: &self.state.supervisor_outcome,
        }
    }
}
