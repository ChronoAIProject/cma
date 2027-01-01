use super::{FirstMessageDelivery, FirstMessageFailure, FirstMessageRecord, SandboxModelError};
use crate::first_message_shape::{first_message_startup_step, FirstMessageStartupStep};

impl FirstMessageRecord {
    // formal: core — Pass the code and guidance of the exact budget refusal. | first_message_shape::first_message_startup_step
    pub fn refuse_budget(
        &mut self,
        reason: crate::budget_error::BudgetError,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.refuse_before_dispatch(reason.code(), reason.guidance(), at)
    }

    // formal: core — Pass the code and guidance of the active session limit. | first_message_shape::first_message_startup_step
    pub fn refuse_session_capacity(&mut self, at: String) -> Result<(), SandboxModelError> {
        let kind = cma_types::admission::CapacityKind::ActiveSessions;
        self.refuse_before_dispatch(kind.code(), kind.guidance(), at)
    }

    // formal: core — Check the stored record, then fail only the queued message that was never attempted. | first_message_shape::first_message_startup_step
    fn refuse_before_dispatch(
        &mut self,
        code: &str,
        guidance: &str,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if first_message_startup_step(&self.delivery_shape()) != FirstMessageStartupStep::Fail {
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
    // formal: core — Validate existing data before applying the startup decision to the stored delivery fields. | first_message_shape::first_message_startup_step
    pub fn fail_startup(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.validate()?;
        // A bound creation command can finish before startup does. Keep its
        // terminal evidence while allowing the Agent's failure to publish.
        match first_message_startup_step(&self.delivery_shape()) {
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::first_message_shape::{self as shape, first_message_unattempted};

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
            let observed = record.delivery_shape();
            assert!(first_message_unattempted(&observed));
            assert_eq!(first_message_startup_step(&observed), step);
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
            assert_eq!(record.delivery_shape().state, named);
            let observed = record.delivery_shape();
            assert!(first_message_unattempted(&observed));
            assert_eq!(first_message_startup_step(&observed), step);
            record.attempt = 1;
            let observed = record.delivery_shape();
            assert!(!first_message_unattempted(&observed));
            assert_eq!(first_message_startup_step(&observed), Refuse);
        }
    }
}
