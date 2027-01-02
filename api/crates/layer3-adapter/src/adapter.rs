//! The kernel-neutral sandbox adapter contract.
use crate::desktop_ownership::{challenge, open, DesktopOwnedRuntime};
use crate::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxOwnerChallenge, SandboxOwnerConfirmation,
    SandboxTransportOwner,
};
use crate::stale_turn::StaleTurnProducer;
use tokio::sync::mpsc;
mod contract;
mod refusals;
mod runtime_inspection;
mod runtime_provision;
mod validation;
use crate::{
    wire::v4, AdapterCapabilities, AgentOpenRequest, AgentSlot, ConversationChannel,
    ConversationUpdate, ResourceReading, Result, RuntimeAdoptionRequest, RuntimeHandle,
    RuntimeObservation, RuntimeProvisionRequest, RuntimeTransitionAction, RuntimeTransitionPermit,
    SandboxSpec,
};
use validation::{require_admitted_context, unsupported};

pub use contract::SandboxAdapter;

/// The runtime choices to assert while attaching to a recorded conversation.
/// The model may be absent on legacy Agents that use the runtime default.
#[derive(Clone, PartialEq, Eq)]
pub struct RetainedAgentSettings {
    pub permission: crate::PermissionLevel,
    pub model: Option<String>,
    pub reasoning_effort: crate::ReasoningEffort,
    /// An admitted runtime operation already loaded the exact conversation.
    pub reopened_before_attach: bool,
    /// Previously confirmed instructions to restore on explicit Restart.
    pub restart_instructions: Option<String>,
}

impl std::fmt::Debug for RetainedAgentSettings {
    // formal: blocked — Format the exact public debug fields selected by retained_settings_debug_fields. | std::fmt | Format each selected field in order with its original Debug implementation. | retained_settings_debug_reports_instruction_presence_without_content
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use cma_sandbox_adapter::hosted_observation::{
            retained_settings_debug_fields, RetainedSettingsDebugValue,
        };

        let mut output = formatter.debug_struct("RetainedAgentSettings");
        let fields = retained_settings_debug_fields(
            &self.permission,
            &self.model,
            &self.reasoning_effort,
            self.restart_instructions.as_deref(),
        );
        for (name, value) in fields {
            match value {
                RetainedSettingsDebugValue::Permission(value) => output.field(name, value),
                RetainedSettingsDebugValue::Model(value) => output.field(name, value),
                RetainedSettingsDebugValue::ReasoningEffort(value) => output.field(name, value),
                RetainedSettingsDebugValue::HasRestartInstructions(value) => output.field(name, &value),
            };
        }
        output.finish()
    }
}

impl RetainedAgentSettings {
    // formal: no decision — Carry permission without any model, effort or instructions selection.
    pub fn permission_only(permission: crate::PermissionLevel) -> Self {
        Self {
            permission,
            model: None,
            reasoning_effort: crate::ReasoningEffort::Low,
            reopened_before_attach: false,
            restart_instructions: None,
        }
    }
}

impl From<&crate::RuntimeOptions> for RetainedAgentSettings {
    // formal: no decision — Project the legacy permission without selecting a model.
    fn from(options: &crate::RuntimeOptions) -> Self {
        Self::permission_only(options.permission)
    }
}

/// Observation from the current attachment's model and effort RPCs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedChoiceRestore {
    NotAttempted,
    Applied,
    ModelAndEffortRefused,
    EffortRefused,
}
