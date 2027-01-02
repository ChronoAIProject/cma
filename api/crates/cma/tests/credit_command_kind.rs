#[path = "../src/store/agent_commands/credit_command_kind.rs"]
mod credit_command_kind;

use credit_command_kind::command_kind_for_credit;
use layer2_core::sandbox::agent_io::{AgentCommand, AgentInput};
use layer2_core::sandbox::{AgentApprovalDecision, AgentOperationKind};

#[test]
fn command_credit_projects_each_original_kind() {
    use AgentOperationKind::{AnswerApproval, Interrupt, SendMessage, Steer};

    assert_eq!(
        command_kind_for_credit(&AgentCommand::message("Open the project.")),
        SendMessage
    );
    assert_eq!(
        command_kind_for_credit(&AgentCommand::Steer {
            input: AgentInput::text("Keep the current worktree."),
        }),
        Steer
    );
    assert_eq!(command_kind_for_credit(&AgentCommand::Interrupt), Interrupt);
    assert_eq!(
        command_kind_for_credit(&AgentCommand::AnswerApproval {
            approval_id: "approval-1".into(),
            decision: AgentApprovalDecision::Allow,
        }),
        AnswerApproval
    );
}
