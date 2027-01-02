use layer2_core::sandbox::agent_io::AgentCommand;
use layer2_core::sandbox::AgentOperationKind;

// formal: blocked — Project each command to its exact operation kind before credit preflight. | layer2 command payload | Layer 2 AgentCommand::kind reads the Serde command with AgentInput and BTreeMap payloads before the proved command_credit_preflight rule. | command_credit_projects_each_original_kind
pub(super) fn command_kind_for_credit(command: &AgentCommand) -> AgentOperationKind {
    command.kind()
}
