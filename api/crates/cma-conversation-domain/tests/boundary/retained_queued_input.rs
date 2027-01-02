use std::cell::RefCell;

use cma_conversation_domain::queued_input_rules::{
    QueuedInput, QueuedInputCommand, QueuedInputStatus,
};
use cma_conversation_domain::retained_queued_input::{
    RetainedEdit, effective_queued_command, queued_command_tag, queued_status_tag,
    validate_retained_edit,
};
use cma_conversation_types::sandbox::AgentApprovalDecision;
use cma_conversation_types::sandbox::agent_io::{
    AgentCommand, AgentContent, AgentInput, AgentInputOrder, AgentResponseStatus,
};
use cma_conversation_types::sandbox::task_acceptance::{
    TaskAcceptanceAction, TaskAcceptanceIntent,
};
use cma_types::{SubjectId, ids::AgentCommandId, resource_access::ResourceActor};

fn observed(actor: &ResourceActor, tag: QueuedInputCommand) -> QueuedInput<'_> {
    QueuedInput {
        command: tag,
        actor,
        status: QueuedInputStatus::InProgress,
        launch_grant: false,
        continuation: false,
        external_event: false,
        dispatched: true,
        observed: false,
        failed: false,
        targeted: true,
        untouched: false,
    }
}

#[test]
fn retained_command_and_status_tags_use_the_actual_variants() {
    for (command, expected) in [
        (AgentCommand::message("text"), QueuedInputCommand::Message),
        (
            AgentCommand::Steer {
                input: AgentInput::text("text"),
            },
            QueuedInputCommand::Steer,
        ),
        (AgentCommand::Interrupt, QueuedInputCommand::Interrupt),
        (
            AgentCommand::AnswerApproval {
                approval_id: "approval".into(),
                decision: AgentApprovalDecision::Allow,
            },
            QueuedInputCommand::AnswerApproval,
        ),
    ] {
        assert_eq!(queued_command_tag(&command), expected);
    }
    for (status, expected) in [
        (AgentResponseStatus::Queued, QueuedInputStatus::Queued),
        (
            AgentResponseStatus::InProgress,
            QueuedInputStatus::InProgress,
        ),
        (
            AgentResponseStatus::WaitingAction,
            QueuedInputStatus::WaitingAction,
        ),
        (AgentResponseStatus::Completed, QueuedInputStatus::Completed),
        (AgentResponseStatus::Failed, QueuedInputStatus::Failed),
        (AgentResponseStatus::Cancelled, QueuedInputStatus::Cancelled),
    ] {
        assert_eq!(queued_status_tag(status), expected);
    }
}

#[test]
fn retained_edit_reads_canonical_text_only_after_exact_header_and_actor() {
    let id = AgentCommandId("command".into());
    let foreign = AgentCommandId("other".into());
    let actor = ResourceActor::Human {
        subject: SubjectId::new("owner"),
    };
    let edit = RetainedEdit {
        schema_version: 1,
        command_id: &id,
        command_revision: 2,
        text: " edit é\n",
    };
    for invalid in [
        RetainedEdit {
            schema_version: 2,
            ..edit
        },
        RetainedEdit {
            command_id: &foreign,
            ..edit
        },
        RetainedEdit {
            command_revision: 1,
            ..edit
        },
        RetainedEdit {
            command_revision: 8,
            ..edit
        },
    ] {
        assert_eq!(
            validate_retained_edit(
                invalid,
                &id,
                7,
                || panic!("read facts after refusal"),
                |_| -> Result<(), ()> { panic!("canonicalized after refusal") }
            ),
            Err(())
        );
    }
    let facts = observed(&actor, QueuedInputCommand::Message);
    for denied in [
        QueuedInput {
            launch_grant: true,
            ..facts
        },
        QueuedInput {
            continuation: true,
            ..facts
        },
        QueuedInput {
            external_event: true,
            ..facts
        },
        QueuedInput {
            command: QueuedInputCommand::Steer,
            ..facts
        },
    ] {
        assert_eq!(
            validate_retained_edit(
                edit,
                &id,
                7,
                || denied,
                |_| -> Result<(), ()> { panic!("canonicalized an ineligible command") }
            ),
            Err(())
        );
    }
    let order = RefCell::new(Vec::new());
    for valid in [false, true] {
        let actual = validate_retained_edit(
            edit,
            &id,
            7,
            || {
                order.borrow_mut().push("facts");
                facts
            },
            |text| {
                order.borrow_mut().push("canonical");
                assert_eq!(text, edit.text);
                valid.then_some(()).ok_or(())
            },
        );
        assert_eq!(actual.is_ok(), valid);
    }
    assert_eq!(
        *order.borrow(),
        ["facts", "canonical", "facts", "canonical"]
    );
}

#[test]
fn retained_edit_replaces_only_message_content_and_keeps_unedited_commands() {
    let id = AgentCommandId("command".into());
    let actor = ResourceActor::Human {
        subject: SubjectId::new("owner"),
    };
    let text = " edited é\n";
    let edit = RetainedEdit {
        schema_version: 1,
        command_id: &id,
        command_revision: 5,
        text,
    };
    let input: AgentInput<()> = AgentInput {
        content: vec![
            AgentContent::Text { text: "old".into() },
            AgentContent::Text {
                text: " second".into(),
            },
        ],
        task_acceptance: Some(TaskAcceptanceIntent {
            version: 1,
            action: TaskAcceptanceAction::Retry {
                task_id: AgentCommandId("task".into()),
                after_turn_sequence: 3,
            },
        }),
    };
    let order = AgentInputOrder::AfterTurn {
        turn_sequence: Some(7),
    };
    let original = AgentCommand::Message {
        input: input.clone(),
        order,
        metadata: "metadata",
    };
    let facts = observed(&actor, QueuedInputCommand::Message);
    let effective = effective_queued_command(
        original.clone(),
        Some(edit),
        &id,
        6,
        || facts,
        |actual| {
            assert_eq!(actual, text);
            Ok(vec![AgentContent::Text { text: actual.into() }])
        },
    );
    assert_eq!(
        effective,
        Ok(AgentCommand::Message {
            input: AgentInput {
                content: vec![AgentContent::Text { text: text.into() }],
                ..input
            },
            order,
            metadata: "metadata",
        })
    );
    assert_eq!(
        effective_queued_command(
            original.clone(),
            None,
            &id,
            0,
            || panic!("read absent edit facts"),
            |_| panic!("canonicalized absent edit")
        ),
        Ok(original)
    );
    let steer = AgentCommand::Steer {
        input: AgentInput::<()> {
            content: Vec::new(),
            task_acceptance: None,
        },
    };
    assert_eq!(
        effective_queued_command::<_, &str>(steer, Some(edit), &id, 6, || facts,
            |actual| Ok(vec![AgentContent::Text { text: actual.into() }])
        ),
        Err(())
    );
}
