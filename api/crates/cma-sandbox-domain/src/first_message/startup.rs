use super::{FirstMessageDelivery, FirstMessageFailure, FirstMessageRecord, SandboxModelError};
use crate::first_message_shape::{first_message_startup_route, FirstMessageStartupRoute};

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

    // formal: core — Validate the retained record, use its original delivery fields, and retain the existing refusal and failure write. | first_message_shape::first_message_startup_route
    fn refuse_before_dispatch(
        &mut self,
        code: &str,
        guidance: &str,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if !matches!(
            first_message_startup_route(&self.delivery_shape()),
            FirstMessageStartupRoute::FailQueued
        ) {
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
    // formal: core — Use the checked delivery route after the existing validation, then apply the selected startup failure. | first_message_shape::first_message_startup_route
    pub fn fail_startup(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.validate()?;
        match first_message_startup_route(&self.delivery_shape()) {
            FirstMessageStartupRoute::PreserveFailure => return Ok(()),
            FirstMessageStartupRoute::Refuse => {
                return Err(SandboxModelError::invalid_value("first_message.startup_failure"));
            }
            FirstMessageStartupRoute::FailQueued => {}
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
