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
