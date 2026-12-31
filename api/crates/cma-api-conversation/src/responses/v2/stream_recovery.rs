use super::{
    super::read_cycle::{can_recover, custody, read_category},
    Open,
};
use layer2_core::sandbox::AgentReadError;

impl Open {
    // formal: no decision — Execute the original owner's guarded durable handoff and clear only unreleased state.
    pub(super) fn resume_from_durable(&mut self) -> bool {
        if !self.authorization.use_personal_durable_reads() {
            return false;
        }
        self.observation = None;
        self.durable_recovery = true;
        // Rebuild unreleased frames from current durable history. The next
        // sequence is the first frame this connection has not yet released.
        self.pending.clear();
        self.seen = None;
        self.terminal = false;
        self.more = false;
        self.pagination_required = false;
        true
    }

    // formal: core — Apply the selected recovery and preserve the current unreleased sequence. | replay_rules::read_recovery
    pub(super) fn resume_from_durable_history(&mut self, error: &AgentReadError) -> bool {
        can_recover(error, self.observation.as_ref()) && self.resume_from_durable()
    }

    // formal: core — Record the observed custody and the result of the guarded recovery. | replay_rules::read_recovery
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
