use super::{FirstMessageDelivery, FirstMessageFailure, FirstMessageRecord, SandboxModelError};
use cma_sandbox_domain::first_message_shape::{
    self as shape, first_message_startup_step, first_message_unattempted, FirstMessageShape,
    FirstMessageStartupStep,
};

/// Both answers of the startup rules for one stored record.
struct StartupDecision {
    unattempted: bool,
    step: FirstMessageStartupStep,
}

impl FirstMessageRecord {
    pub fn refuse_budget(
        &mut self,
        reason: crate::budget::BudgetError,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.refuse_before_dispatch(reason.code(), reason.guidance(), at)
    }

    pub fn refuse_session_capacity(&mut self, at: String) -> Result<(), SandboxModelError> {
        let kind = crate::admission::CapacityKind::ActiveSessions;
        self.refuse_before_dispatch(kind.code(), kind.guidance(), at)
    }

    fn refuse_before_dispatch(
        &mut self,
        code: &str,
        guidance: &str,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if self.state != FirstMessageDelivery::Queued || !self.unattempted() {
            return Err(SandboxModelError::invalid_value(
                "first_message.admission_refusal",
            ));
        }
        self.state = FirstMessageDelivery::Failed;
        self.failed_at = Some(at.clone());
        self.failure = Some(FirstMessageFailure::new(code, guidance, false, at)?);
        self.validate()
    }
    /// Close a never-dispatched creation input when conversation startup ends.
    /// This does not authorize retry on the failed Agent or invent a turn.
    // formal: blocked — Validate the record, then retain, fail or refuse it by its state and attempt fields. | cross-crate call | Sandbox Domain proves the step of every state. This function validates the record first and leaves a refused record unchanged. | sandbox::agent_capacity_recovery::tests::first_message_outcome_survives_repeated_dry_runs_and_restart
    pub fn fail_startup(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.validate()?;
        // A bound creation command can finish before startup does. Keep its
        // terminal evidence while allowing the Agent's failure to publish.
        match self.startup_decision().step {
            FirstMessageStartupStep::Retain => return Ok(()),
            FirstMessageStartupStep::Fail => {}
            FirstMessageStartupStep::Refuse => {
                return Err(SandboxModelError::invalid_value(
                    "first_message.startup_failure",
                ));
            }
        }
        self.state = FirstMessageDelivery::Failed;
        self.failed_at = Some(at.clone());
        self.failure = Some(FirstMessageFailure::new(
            "agent_startup_failed",
            "Conversation startup failed before dispatch. Inspect the Agent failure; after repair, create a replacement Agent.",
            false,
            at,
        )?);
        self.validate()
    }

    pub(super) fn unattempted_startup_failure(&self) -> bool {
        self.unattempted()
            && self.failure.as_ref().is_some_and(|failure| {
                matches!(
                    failure.code.as_str(),
                    "agent_startup_failed"
                        | "owner_budget_exhausted"
                        | "turn_budget_exhausted"
                        | "budget_unavailable"
                        | "platform_budget_exhausted"
                        | "session_capacity_unavailable"
                ) && !failure.retryable
                    && self.failed_at.as_ref() == Some(&failure.occurred_at)
            })
    }

    // formal: blocked — Return the attempt answer for every attempt field of this record. | cross-crate call | Sandbox Domain proves that all eight attempt fields are empty. This function returns that answer. | sandbox::agent_operation_tests::command_evidence_tests::budget_recovery_tests::unattempted_first_message_budget_refusal_is_terminal_and_not_replayable
    fn unattempted(&self) -> bool {
        self.startup_decision().unattempted
    }

    // formal: blocked — Return both startup answers for this record. | cross-crate call | Sandbox Domain proves both answers. This function asks both rules about the same record. | sandbox::first_message::startup::tests::every_stored_state_reaches_the_startup_rules_under_its_own_name
    fn startup_decision(&self) -> StartupDecision {
        let record = self.startup_shape();
        StartupDecision {
            unattempted: first_message_unattempted(&record),
            step: first_message_startup_step(&record),
        }
    }

    // formal: blocked — Pass the stored state as the state of the same name, with every attempt field and the terminal evidence. | cross-crate call | Sandbox Domain proves both answers for this record. This function names each of the seven stored states and passes every field. | sandbox::first_message::startup::tests::every_stored_state_reaches_the_startup_rules_under_its_own_name
    fn startup_shape(&self) -> FirstMessageShape<'_> {
        FirstMessageShape {
            state: match self.state {
                FirstMessageDelivery::Queued => shape::FirstMessageDelivery::Queued,
                FirstMessageDelivery::DispatchFenced => shape::FirstMessageDelivery::DispatchFenced,
                FirstMessageDelivery::WriteConfirmed => shape::FirstMessageDelivery::WriteConfirmed,
                FirstMessageDelivery::ExecutionObserved => {
                    shape::FirstMessageDelivery::ExecutionObserved
                }
                FirstMessageDelivery::Completed => shape::FirstMessageDelivery::Completed,
                FirstMessageDelivery::Failed => shape::FirstMessageDelivery::Failed,
                FirstMessageDelivery::RecoveryRequired => {
                    shape::FirstMessageDelivery::RecoveryRequired
                }
            },
            attempt: self.attempt,
            recovery_generation: self.recovery_generation,
            fence_sequence: self.fence_sequence,
            dispatch_generation: self.dispatch_generation,
            turn_sequence: self.turn_sequence,
            dispatch_fenced_at: self.dispatch_fenced_at.as_deref(),
            write_confirmed_at: self.write_confirmed_at.as_deref(),
            execution_observed_at: self.execution_observed_at.as_deref(),
            completed_at: self.completed_at.as_deref(),
            failed_at: self.failed_at.as_deref(),
            failure: self
                .failure
                .as_ref()
                .map(|failure| shape::FirstMessageFailureShape {
                    code: &failure.code,
                    detail: &failure.detail,
                    retryable: failure.retryable,
                    occurred_at: &failure.occurred_at,
                }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: &str = "2026-09-05T00:30:00Z";

    #[test]
    fn every_stored_state_reaches_the_startup_rules_under_its_own_name() {
        use FirstMessageDelivery as Stored;
        use FirstMessageStartupStep::{Fail, Refuse, Retain};
        let queued = FirstMessageRecord::new("launch-1", "Prove the theorem", NOW).unwrap();
        let mut failed = queued.clone();
        failed.fail_startup(NOW.into()).unwrap();
        for (record, step) in [(&queued, Fail), (&failed, Retain)] {
            record.validate().unwrap();
            let decision = record.startup_decision();
            assert!(decision.unattempted);
            assert_eq!(decision.step, step);
        }
        for (stored, named, step) in [
            (Stored::Queued, shape::FirstMessageDelivery::Queued, Fail),
            (
                Stored::DispatchFenced,
                shape::FirstMessageDelivery::DispatchFenced,
                Refuse,
            ),
            (
                Stored::WriteConfirmed,
                shape::FirstMessageDelivery::WriteConfirmed,
                Refuse,
            ),
            (
                Stored::ExecutionObserved,
                shape::FirstMessageDelivery::ExecutionObserved,
                Refuse,
            ),
            (
                Stored::Completed,
                shape::FirstMessageDelivery::Completed,
                Refuse,
            ),
            (Stored::Failed, shape::FirstMessageDelivery::Failed, Retain),
            (
                Stored::RecoveryRequired,
                shape::FirstMessageDelivery::RecoveryRequired,
                Refuse,
            ),
        ] {
            let mut record = queued.clone();
            record.state = stored;
            // Five states share one answer, so the name itself is checked too.
            assert_eq!(record.startup_shape().state, named);
            let decision = record.startup_decision();
            assert!(decision.unattempted);
            assert_eq!(decision.step, step);
            record.attempt = 1;
            let decision = record.startup_decision();
            assert!(!decision.unattempted);
            assert_eq!(decision.step, Refuse);
        }
    }
}
