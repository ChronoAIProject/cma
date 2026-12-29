//! Reconstruct the notification payload and replay key from a stored request.

use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_io::{AgentCommand, AgentInput};

use super::AgentAccessRecord;

impl AgentAccessRecord {
    // formal: blocked — Render the stored approval and its exact service list. | layer2_core and formatting | The typed approval reader and the retained text format are exercised at the boundary. | agent_access_requests::notification_payload_retains_its_message_key_and_dispatch
    pub fn notification_text(&self) -> Result<String, AgentAccessError> {
        let services = self
            .approved_services()?
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        Ok(format!("The owner approved service access request {}. The updated agent key has been delivered to this Sandbox with access to: {}. Continue the original task in this conversation and retry the service operation that needed access. Do not print or reveal credentials.", self.id, services))
    }

    // formal: blocked — Keep the base idempotency key for attempt zero and append the retry number for positive attempts. | formatting | The literal stored key and its retry form are pinned by the boundary case. | agent_access_requests::notification_payload_retains_its_message_key_and_dispatch
    pub fn notification_key(&self) -> String {
        match self
            .progress
            .notification_intent
            .as_ref()
            .map(|intent| intent.attempt)
        {
            Some(attempt) if attempt > 0 => format!("agent-access:{}:ready:{attempt}", self.id),
            _ => format!("agent-access:{}:ready", self.id),
        }
    }

    // formal: blocked — A targeted turn gives a steer command and an untargeted notification gives a message. | layer2_core AgentCommand | The command constructors and input text are checked through the public methods. | agent_access_requests::notification_payload_retains_its_message_key_and_dispatch
    pub fn notification_command(&self) -> Result<AgentCommand, AgentAccessError> {
        let text = self.notification_text()?;
        Ok(
            if self
                .progress
                .notification_intent
                .as_ref()
                .is_some_and(|intent| intent.target_turn.is_some())
            {
                AgentCommand::Steer {
                    input: AgentInput::text(text),
                }
            } else {
                AgentCommand::message(text)
            },
        )
    }
}
