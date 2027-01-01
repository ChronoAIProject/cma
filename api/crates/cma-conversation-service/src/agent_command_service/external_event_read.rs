use super::{
    event_context_rules::{
        event_context_binding, event_context_legacy_release, event_context_payload,
        RetainedEventContext,
    },
    *,
};
use layer2_core::sandbox::binding::BindingConversationAuthority;

#[path = "external_event_read_diagnostics.rs"]
mod diagnostics;
use diagnostics::observe;
pub use diagnostics::ExternalContextObservation;

impl AgentCommandService {
    /// Locate immutable transport context independently of provider-owned affinity.
    /// Authorization is applied to the actual retained Agent before returning data.
    // formal: no decision — Find the Agent of the event, then read the context under its authority.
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
                self.store
                    .get_external_event_command(&key)
                    .await?
                    .ok_or(CommandLedgerError::NotFound.into())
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
    // formal: core — Return the context of the event from one read of its command. | ResourceAccessService and AgentCommandStore | The binding is compared before the record, and the fence comes after both. No second lookup is made. Also decided by agent_command_service::event_context_rules::event_context_binding. | agent_command_service::event_context_rules::event_context_payload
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
                self.store
                    .get_external_event_command(&key)
                    .await?
                    .ok_or(CommandLedgerError::NotFound.into())
            })
            .await?;
            record.validate()?;
            let agent = record.receipt.envelope.agent_id.clone();

            let target = ResourceTarget::Agent { agent_id: agent };
            let capability = ResourceCapability::ViewHistory;
            let authorized = observe("resource_authorization", async {
                Ok(bounded(self.access.authorize(
                    context,
                    credential,
                    &target,
                    capability,
                    AccessPurpose::Read,
                ))
                .await??)
            })
            .await?;
            let proof = current_binding(authorized.binding_authority(), binding)?;

            // Validate the buffered record against the current proof before the
            // final fence. No second command lookup is permitted on this path.
            let context = retained_context(proof, &key, &record)?;

            observe(
                "final_release_fence",
                self.fence(&authorized, &target, capability),
            )
            .await?;
            Ok(context)
        })
        .await
    }
    /// Only current binding authority can read its own retained external context.
    /// Revalidate after buffering so rotation or retirement can revoke the read.
    // formal: core — Return the context of the event from a fresh read of its command. | ResourceAccessService and AgentCommandStore | The refusal of the last fence wins over an error of the read. Also decided by agent_command_service::event_context_rules::event_context_binding, agent_command_service::event_context_rules::event_context_payload. | agent_command_service::event_context_rules::event_context_legacy_release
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
        let capability = ResourceCapability::ViewHistory;
        let authorized = observe("resource_authorization", async {
            Ok(bounded(self.access.authorize(
                context,
                credential,
                &target,
                capability,
                AccessPurpose::Read,
            ))
            .await??)
        })
        .await?;
        let proof = current_binding(authorized.binding_authority(), binding)?;
        let key = external_event_key(&format!("binding:{binding}"), conversation, event);
        let read = observe("retained_command_recheck", async {
            Ok(self
                .with_authority_bound(
                    &authorized,
                    capability,
                    self.store.get_external_event_command(&key),
                )
                .await??)
        })
        .await;
        let fence = observe(
            "final_release_fence",
            self.fence(&authorized, &target, capability),
        )
        .await;
        let record =
            event_context_legacy_release(read, fence)?.ok_or(CommandLedgerError::NotFound)?;
        record.validate()?;
        retained_context(proof, &key, &record)
    }
}

/// The current proof of exactly the requested binding.
// formal: core — Return the current proof only for the binding that was asked for. | Binding proof of Layer 2 | Another binding and a missing proof are not found. | agent_command_service::event_context_rules::event_context_binding
fn current_binding<'a>(
    proof: Option<&'a BindingConversationAuthority>,
    binding: &str,
) -> Result<&'a BindingConversationAuthority, CommandAdmissionError> {
    if !event_context_binding(
        binding,
        proof.map(|proof| proof.binding.binding_id.as_str()),
    ) {
        return Err(CommandLedgerError::NotFound.into());
    }
    proof.ok_or(CommandLedgerError::NotFound.into())
}

/// The context that the command of this exact event has retained.
// formal: core — Return the context that the command of this event has retained. | Binding proof of Layer 2 | The proof checks the command first. A wrong key and a missing context are both damage. | agent_command_service::event_context_rules::event_context_payload
fn retained_context(
    proof: &BindingConversationAuthority,
    key: &str,
    record: &AdmittedAgentCommand,
) -> Result<ExternalEventContext, CommandAdmissionError> {
    let envelope = &record.receipt.envelope;
    proof.require_command(envelope)?;
    match event_context_payload(
        key,
        envelope.external_event_key().as_deref(),
        envelope.command.external_event(),
    ) {
        RetainedEventContext::Found(context) => Ok(context.clone()),
        RetainedEventContext::WrongEventKey | RetainedEventContext::MissingPayload => {
            Err(CommandLedgerError::Corrupt.into())
        }
    }
}
