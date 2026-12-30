//! Reconstruct the notification payload and replay key from a stored request.

use layer2_core::sandbox::agent_access::AgentAccessError;
use layer2_core::sandbox::agent_io::{AgentCommand, AgentInput};

use super::{record_checks, AgentAccessRecord};

impl AgentAccessRecord {
    // formal: blocked — Render the stored approval and its exact service list. | layer2_core and formatting | The typed approval reader and the retained text format are exercised at the boundary. | agent_access_worker::notification_payload_retains_its_message_key_and_dispatch
    pub fn notification_text(&self) -> Result<String, AgentAccessError> {
        let services = self
            .approved_services()?
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        Ok(format!("The owner approved service access request {}. The updated agent key has been delivered to this Sandbox with access to: {}. Continue the original task in this conversation and retry the service operation that needed access. Do not print or reveal credentials.", self.id, services))
    }

    // formal: core — Retain the base idempotency key and append an exact positive retry number. | formatting | Format the selected suffix with the original request key prefix. | agent_access_requests::record_checks::notification_retry_suffix
    pub fn notification_key(&self) -> String {
        let attempt = self
            .progress
            .notification_intent
            .as_ref()
            .map(|intent| intent.attempt);
        match record_checks::notification_retry_suffix(attempt) {
            Some(attempt) => format!("agent-access:{}:ready:{attempt}", self.id),
            None => format!("agent-access:{}:ready", self.id),
        }
    }

    // formal: core — A targeted turn gets Steer and the original notification gets Message. | layer2_core AgentCommand | Convert the selected dispatch and original payload through the domain constructors. | agent_access_requests::record_checks::notification_uses_steer
    pub fn notification_command(&self) -> Result<AgentCommand, AgentAccessError> {
        let text = self.notification_text()?;
        let turn = self
            .progress
            .notification_intent
            .as_ref()
            .and_then(|intent| intent.target_turn);
        Ok(if record_checks::notification_uses_steer(turn) {
            AgentCommand::Steer {
                input: AgentInput::text(text),
            }
        } else {
            AgentCommand::message(text)
        })
    }
}
