use super::{
    super::read_cycle::{acquire_durable_permit, custody, read_category},
    Open,
};
use layer2_core::sandbox::{agent_observation::AgentObservationSubscription, AgentReadError};

impl Open {
    pub(super) fn resume_from_durable_permit(&mut self) -> bool {
        let Some(permit) =
            acquire_durable_permit(&self.state.durable_recovery_slots, &mut self.authorization)
        else {
            return false;
        };
        self.observation = None;
        self.durable_recovery = Some(permit);
        // Rebuild unreleased frames from current durable history. The next
        // sequence is the first frame this connection has not yet released.
        self.pending.clear();
        self.seen = None;
        self.terminal = false;
        self.more = false;
        self.pagination_required = false;
        true
    }

    pub(super) fn resume_from_durable_history(&mut self, error: &AgentReadError) -> bool {
        matches!(error, AgentReadError::Unavailable(_))
            && self
                .observation
                .as_ref()
                .is_some_and(AgentObservationSubscription::custody_lost)
            && self.resume_from_durable_permit()
    }

    pub(super) fn recover_after(
        &mut self,
        stage: &'static str,
        error: &AgentReadError,
        read_deadline: tokio::time::Instant,
    ) -> bool {
        let custody = custody(self.observation.as_ref());
        let recovery = self.resume_from_durable_history(error);
        self.failures.record(
            "paged",
            self.next,
            (stage, read_category(error)),
            custody,
            recovery.then_some("durable"),
            Some((read_deadline, self.authorization.revalidation_deadline())),
        );
        recovery
    }
}
