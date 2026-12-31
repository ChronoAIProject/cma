use super::{FirstMessageDelivery, FirstMessageFailure, FirstMessageRecord, SandboxModelError};
use crate::first_message_shape::{
    first_message_startup_step, first_message_unattempted, FirstMessageStartupStep,
};

impl FirstMessageRecord {
    pub fn refuse_budget(
        &mut self,
        reason: crate::budget_error::BudgetError,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.refuse_before_dispatch(reason.code(), reason.guidance(), at)
    }

    pub fn refuse_session_capacity(&mut self, at: String) -> Result<(), SandboxModelError> {
        let kind = cma_types::admission::CapacityKind::ActiveSessions;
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

    // formal: core — Check all eight attempt fields from the retained record. | first_message_shape::first_message_unattempted
    fn unattempted(&self) -> bool {
        first_message_unattempted(&self.delivery_shape())
    }
}
