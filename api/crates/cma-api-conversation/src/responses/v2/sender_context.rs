//! Provider-only input decoration. Retained commands use existing text content.
use super::{error, routing, BindingRouteError, ResponsesV2State};
use crate::replay_rules::{sender_observation, sender_prefix, sender_route};
use crate::AuthenticatedResourceCaller;
use axum::response::Response;
use layer2_core::sandbox::agent_io::{
    AgentCommand, AgentContent, CommandLedgerError, CommandSubmission,
};

impl ResponsesV2State {
    pub(super) async fn apply_sender_context(
        &self,
        auth: &AuthenticatedResourceCaller,
        submission: &mut CommandSubmission,
        generation: u64,
    ) -> Result<(), Box<Response>> {
        let stored = self.retained_sender_command(auth, submission).await?;
        if let Ok(stored) = sender_observation(stored) {
            if submission.command.canonical().as_ref() == Ok(&stored) {
                return Ok(());
            }
            let candidate = self.locally_prefixed(submission);
            if candidate
                .as_ref()
                .is_some_and(|candidate| candidate.command == stored)
            {
                *submission = candidate.expect("matched candidate");
                return Ok(());
            }
            return Err(conflict());
        }
        let router = self
            .event_router
            .as_ref()
            .ok_or_else(|| Box::new(routing::error(BindingRouteError::SenderUnavailable)))?;
        let event = submission
            .command
            .external_event()
            .expect("event checked by caller");
        let line = router
            .verified_sender_line(auth, event, generation)
            .await
            .map_err(|error| Box::new(routing::error(error)))?;
        prefix(submission, line)
            .map_err(|_| Box::new(routing::error(BindingRouteError::SenderUnsupported)))
    }

    /// Disabled policies reach this only after the ordinary ledger reports a
    /// key conflict. Complete equality grants replay of existing work only.
    pub(super) async fn replay_sender_context(
        &self,
        auth: &AuthenticatedResourceCaller,
        submission: &CommandSubmission,
    ) -> Result<Option<CommandSubmission>, Box<Response>> {
        let Some(candidate) = self.locally_prefixed(submission) else {
            return Ok(None);
        };
        let stored = self.retained_sender_command(auth, submission).await?;
        Ok(stored
            .filter(|stored| *stored == candidate.command)
            .map(|_| candidate))
    }

    // formal: no decision — Forward the original credential, Agent and idempotency key to the retained read.
    async fn retained_sender_command(
        &self,
        auth: &AuthenticatedResourceCaller,
        submission: &CommandSubmission,
    ) -> Result<Option<AgentCommand>, Box<Response>> {
        let credential = auth
            .credential
            .as_ref()
            .ok_or_else(|| Box::new(error::unauthenticated()))?;
        self.commands
            .retained_binding_message(
                &auth.context,
                credential.value(),
                &submission.agent_id,
                &submission.idempotency_key,
            )
            .await
            .map_err(|error| Box::new(super::error::binding_admission(error)))
    }

    // formal: core — Obtain the original router and event before requesting the local prefix. | replay_rules::sender_route
    fn locally_prefixed(&self, submission: &CommandSubmission) -> Option<CommandSubmission> {
        let (router, event) = sender_route(
            self.event_router.as_ref(),
            submission.command.external_event(),
        )?;
        let line = router.sender_line(event).ok()?;
        let mut candidate = submission.clone();
        prefix(&mut candidate, line).ok()?;
        Some(candidate)
    }
}

// formal: no decision — Attach the fixed conflict tag to the binding admission response.
fn conflict() -> Box<Response> {
    Box::new(error::binding_admission(
        CommandLedgerError::IdempotencyConflict.into(),
    ))
}
// formal: core — Insert exactly one original sender line ahead of the entire message before canonicalizing. | replay_rules::sender_prefix
fn prefix(submission: &mut CommandSubmission, line: String) -> Result<(), ()> {
    let AgentCommand::Message { input, .. } = &mut submission.command else {
        return Err(());
    };
    // The external event path canonicalizes the input before routing, limiting it to 32 items.
    sender_prefix(&mut input.content, AgentContent::Text { text: line });
    submission.command = submission.command.canonical().map_err(|_| ())?;
    Ok(())
}
