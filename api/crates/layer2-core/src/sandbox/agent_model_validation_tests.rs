use super::*;
use crate::sandbox::command_test_support::{NOW, agent, worktree};
use crate::sandbox::turn_timeout::{TurnTimeout, TurnTimeoutBinding, TurnTimeoutCause};
use crate::sandbox::{AgentOperationIntent, FirstMessageDelivery, WorktreeStatus};

fn model_records(status: AgentStatus) -> (Agent, Worktree) {
    (
        agent(
            "agt_test", "wkt_test", "wks_test", "sb_test", "owner", status,
        ),
        worktree("wkt_test", "wks_test", "sb_test", "agt_test", "owner"),
    )
}

#[test]
fn admission_validates_lineage_bootstrap_shape_then_first_message() {
    let (mut agent, mut tree) = model_records(AgentStatus::Starting);
    tree.status = WorktreeStatus::Creating;
    agent.work.next_fence = 1;
    assert_eq!(agent.validate_for_admission(&tree), Ok(()));

    let mut record = FirstMessageRecord::new("origin", "hello", NOW).unwrap();
    record.state = FirstMessageDelivery::Completed;
    agent.conversation.first_message = Some(record);
    assert_eq!(
        agent.validate_for_admission(&tree),
        Err(SandboxModelError::invalid_value(
            "agent.conversation.first_message.state"
        ))
    );
    agent.conversation.last_seq = 2;
    assert_eq!(
        agent.validate_for_admission(&tree),
        Err(SandboxModelError::invalid_value("agent.admission"))
    );
    tree.base_commit.clear();
    assert_eq!(
        agent.validate_for_admission(&tree),
        Err(SandboxModelError::invalid_value("agent.bootstrap"))
    );
    tree.owner = SubjectId("other".into());
    assert_eq!(
        agent.validate_for_admission(&tree),
        Err(SandboxModelError::Prerequisite {
            resource: "agent",
            detail: "worktree lineage does not match",
        })
    );
}

#[test]
fn prerequisites_return_the_first_original_error() {
    let (mut agent, mut tree) = model_records(AgentStatus::Ready);
    agent.revision = 0;
    tree.agent_id = None;
    tree.status = WorktreeStatus::Creating;
    assert_eq!(
        agent.validate_prerequisites(&tree),
        Err(SandboxModelError::Prerequisite {
            resource: "agent",
            detail: "worktree is not ready",
        })
    );
    tree.status = WorktreeStatus::Ready;
    assert_eq!(
        agent.validate_prerequisites(&tree),
        Err(SandboxModelError::Prerequisite {
            resource: "agent",
            detail: "worktree is already assigned",
        })
    );
    tree.agent_id = Some(agent.id.clone());
    assert_eq!(
        agent.validate_prerequisites(&tree),
        Err(SandboxModelError::invalid_value("agent.revision"))
    );
    agent.revision = 1;
    agent.work.next_fence = 1;
    assert_eq!(
        agent.validate_prerequisites(&tree),
        Err(SandboxModelError::invalid_value("agent.conversation"))
    );
    agent.conversation.conversation_id = Some(" persisted chat ".into());
    agent.conversation.runtime_generation = Some(1);
    assert_eq!(agent.validate_prerequisites(&tree), Ok(()));
}

#[test]
fn conversation_preserves_timeout_queue_and_operation_precedence() {
    let (mut agent, _) = model_records(AgentStatus::Working);
    agent.conversation.conversation_id = Some("chat".into());
    agent.conversation.runtime_generation = Some(1);
    agent.conversation.active_turn = Some(1);
    agent.conversation.last_seq = 2;
    let first = QueuedAgentMessage::new(1, "one".into(), NOW.into()).unwrap();
    let second = QueuedAgentMessage::new(2, "two".into(), NOW.into()).unwrap();
    agent.conversation.queued_messages = vec![first.clone(), second.clone()];
    agent.conversation.operation = Some(
        AgentOperationRecord::new(2, 1, 1, AgentOperationIntent::Interrupt, NOW.into()).unwrap(),
    );
    let binding = TurnTimeoutBinding {
        agent_id: agent.id.clone(),
        creation_key: agent.creation_key.clone(),
        creation_fingerprint: agent.creation_fingerprint.clone(),
        command_id: crate::ids::AgentCommandId("cmd_test".into()),
        turn_sequence: 1,
        operation_sequence: 2,
        runtime_generation: 1,
        runtime_boot: "a".repeat(32),
        conversation_id: "chat".into(),
        prompt_id: layer3_adapter::PromptIdentity::new("chat", 1, 1)
            .as_str()
            .into(),
    };
    let timeout = TurnTimeout::admit(
        binding,
        "712993f5-ce84-4605-91f9-1f61a9b644ab".into(),
        TurnTimeoutCause::ServiceDeadline,
        1_000,
        3_000,
    )
    .unwrap();
    agent.conversation.turn_timeout = Some(timeout.clone());
    assert_eq!(agent.validate_conversation(), Ok(()));

    agent.conversation.queued_messages[1] = first;
    agent.conversation.operation.as_mut().unwrap().sequence = 3;
    let mut foreign = agent.clone();
    foreign.creation_key.push_str("-foreign");
    assert_eq!(
        foreign.validate_conversation(),
        Err(SandboxModelError::invalid_value("agent.turn_timeout"))
    );
    assert_eq!(
        agent.validate_conversation(),
        Err(SandboxModelError::invalid_value("agent.conversation"))
    );
    agent.conversation.queued_messages[1] = second;
    assert_eq!(
        agent.validate_conversation(),
        Err(SandboxModelError::invalid_value("agent.conversation"))
    );
    agent.conversation.operation.as_mut().unwrap().sequence = 2;
    assert_eq!(agent.validate_conversation(), Ok(()));
}
