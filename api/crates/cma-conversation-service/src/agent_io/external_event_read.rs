use crate::external_event_read_policy::{
    EventContext, event_binding_matches, retained_event_context, retained_event_record,
};
use layer2_core::{
    AgentId,
    resource_access::{CallerContext, ResourceTarget},
    sandbox::agent_io::{
        AgentCommandService, CommandAdmissionError, CommandLedgerError, ExternalEventContext,
        ExternalEventReadEffects, external_event_key,
    },
};
#[path = "external_event_read_diagnostics.rs"]
mod diagnostics;
use diagnostics::observe;
pub use diagnostics::ExternalContextObservation;

pub struct ExternalEventReader<'a>(ExternalEventReadEffects<'a>);

impl<'a> ExternalEventReader<'a> {
    // formal: no decision — Borrow the effects of the installed command service.
    pub fn new(commands: &'a AgentCommandService) -> Self {
        Self(commands.external_event_read_effects())
    }

    /// Locate immutable transport context independently of provider-owned affinity.
    /// Authorization is applied to the actual retained Agent before returning data.
    // formal: core — Require the retained record and forward its exact Agent, or propagate the Store refusal. | crate::external_event_read_policy::retained_event_record
    pub async fn external_event_context_for_source(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        binding: &str,
        conversation: &str,
        event: &str,
    ) -> Result<ExternalEventContext, CommandAdmissionError> {
        observe("total", async {
            let key = external_event_key(&format!("binding:{binding}"), conversation, event);
            let record = observe("retained_command_lookup", async {
                let record = self.0.get_external_event_command(&key).await?;
                retained_event_record(record).map_err(|()| CommandLedgerError::NotFound.into())
            })
            .await?;
            self.external_event_context(
                context,
                credential,
                &record.receipt.envelope.agent_id,
                binding,
                conversation,
                event,
            )
            .await
        })
        .await
    }

    /// Read the retained command once, then carry that immutable record through
    /// current authorization and the final release fence. This is deliberately
    /// called only by the explicit rollout flag; the legacy path above remains
    /// the default until production evidence accepts the optimization.
    // formal: core — Require the current binding and exact buffered event before the final fence. | crate::external_event_read_policy::event_binding_matches
    pub async fn external_event_context_for_source_buffered(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        binding: &str,
        conversation: &str,
        event: &str,
    ) -> Result<ExternalEventContext, CommandAdmissionError> {
        observe("total", async {
            let key = external_event_key(&format!("binding:{binding}"), conversation, event);

            let record = observe("retained_command_lookup", async {
                let record = self.0.get_external_event_command(&key).await?;
                retained_event_record(record).map_err(|()| CommandLedgerError::NotFound.into())
            })
            .await?;
            record.validate()?;
            let agent = record.receipt.envelope.agent_id.clone();

            let target = ResourceTarget::Agent { agent_id: agent };
            let authorized = observe(
                "resource_authorization",
                self.0.authorize(context, credential, &target),
            )
            .await?;
            let binding_proof = authorized
                .binding_authority()
                .map(|proof| (proof.binding.binding_id.as_str(), proof));
            let proof = event_binding_matches(binding, binding_proof)
                .ok_or(CommandLedgerError::NotFound)?;

            // Validate the buffered record against the current proof before the
            // final fence. No second command lookup is permitted on this path.
            proof.require_command(&record.receipt.envelope)?;
            let context = checked_retained_context(&record.receipt.envelope, &key)?;

            observe(
                "final_release_fence",
                self.0.fence(&authorized, &target),
            )
            .await?;
            Ok(context)
        })
        .await
    }
    /// Only current binding authority can read its own retained external context.
    /// Revalidate after buffering so rotation or retirement can revoke the read.
    // formal: core — Require the current binding and preserve the timed read across the final fence. | crate::external_event_read_policy::event_binding_matches
    pub async fn external_event_context(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        agent: &AgentId,
        binding: &str,
        conversation: &str,
        event: &str,
    ) -> Result<ExternalEventContext, CommandAdmissionError> {
        let target = ResourceTarget::Agent {
            agent_id: agent.clone(),
        };
        let authorized = observe(
            "resource_authorization",
            self.0.authorize(context, credential, &target),
        )
        .await?;
        let binding_proof = authorized
            .binding_authority()
            .map(|proof| (proof.binding.binding_id.as_str(), proof));
        let proof = event_binding_matches(binding, binding_proof)
            .ok_or(CommandLedgerError::NotFound)?;
        let key = external_event_key(&format!("binding:{binding}"), conversation, event);
        let result = observe(
            "retained_command_recheck",
            self.0.get_command_under_authority(&authorized, &key),
        )
        .await;
        observe(
            "final_release_fence",
            self.0.fence(&authorized, &target),
        )
        .await?;
        let record = retained_event_record(result?).map_err(|()| CommandLedgerError::NotFound)?;
        record.validate()?;
        proof.require_command(&record.receipt.envelope)?;
        checked_retained_context(&record.receipt.envelope, &key)
    }
}

// formal: core — Require the exact retained key and return only its original context. | crate::external_event_read_policy::retained_event_context
fn checked_retained_context(
    envelope: &layer2_core::sandbox::agent_io::AgentCommandEnvelope,
    expected: &str,
) -> Result<ExternalEventContext, CommandAdmissionError> {
    let stored = envelope.external_event_key();
    if !matches!(
        retained_event_context::<&ExternalEventContext>(expected, stored.as_deref(), None),
        EventContext::ReadContext,
    ) {
        return Err(CommandLedgerError::Corrupt.into());
    }
    let context = envelope.command.external_event();
    match retained_event_context(expected, stored.as_deref(), Some(context)) {
        EventContext::Retain(context) => Ok((*context).clone()),
        EventContext::Corrupt | EventContext::ReadContext => Err(CommandLedgerError::Corrupt.into()),
    }
}
