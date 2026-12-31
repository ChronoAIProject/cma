use cma_conversation_types::sandbox::agent_io::{AgentCommand, AgentInput};
use cma_conversation_types::sandbox::AgentOperationKind;
use serde_json::{json, Value};

#[test]
fn message_constructor_keeps_text_append_defaults_and_wire_shape() {
    let command = AgentCommand::message("  brief\n雪  ");
    assert_eq!(
        serde_json::to_value(&command).unwrap(),
        json!({
            "type": "message",
            "input": {"content": [{"type": "text", "text": "  brief\n雪  "}]},
            "order": {"type": "append"},
            "metadata": {},
        })
    );
    assert_eq!(command.kind(), AgentOperationKind::SendMessage);
    assert_eq!(
        serde_json::from_value::<AgentCommand>(json!({
            "type": "message",
            "input": {"content": [{"type": "text", "text": "  brief\n雪  "}]}
        }))
        .unwrap(),
        command,
    );
    assert_eq!(
        serde_json::to_value(AgentInput::text("one")).unwrap(),
        json!({"content": [{"type": "text", "text": "one"}]})
    );
    assert!(serde_json::from_value::<AgentCommand>(json!({
        "type": "message",
        "input": {"content": [{"type": "text", "text": "one"}]},
        "authority": "injected",
    }))
    .is_err());
}

#[test]
fn task_intent_is_message_only_and_keeps_the_declared_wire_form() {
    let intent = json!({
        "version": 1,
        "action": {
            "type": "declare",
            "requirements": [{
                "id": "check_output",
                "required": true,
                "evidence": {"kind": "plan_step", "title": "Check output"}
            }]
        }
    });
    let input = json!({"content": [{"type": "text", "text": "run"}], "task_acceptance": intent});
    let message =
        serde_json::from_value::<AgentCommand>(json!({"type": "message", "input": input})).unwrap();
    let steer =
        serde_json::from_value::<AgentCommand>(json!({"type": "steer", "input": input})).unwrap();

    assert_eq!(
        serde_json::to_value(message.task_acceptance().unwrap()).unwrap(),
        intent,
    );
    assert_eq!(steer.task_acceptance(), None);
    assert_eq!(steer.kind(), AgentOperationKind::Steer);
    assert_eq!(
        serde_json::to_value(&steer).unwrap(),
        json!({"type": "steer", "input": input}),
    );

    let mut invalid = input;
    invalid["task_acceptance"]["action"]["requirements"][0]["evidence"]["owner"] =
        Value::String("untrusted".into());
    assert!(serde_json::from_value::<AgentInput>(invalid).is_err());
}

#[test]
fn all_command_kinds_follow_the_retained_variant() {
    let controls: [AgentCommand; 2] = [
        AgentCommand::Interrupt,
        AgentCommand::AnswerApproval {
            approval_id: "approval".into(),
            decision: cma_conversation_types::sandbox::AgentApprovalDecision::Allow,
        },
    ];
    assert_eq!(
        controls.map(|control| control.kind()),
        [
            AgentOperationKind::Interrupt,
            AgentOperationKind::AnswerApproval
        ]
    );
    assert_eq!(
        AgentCommand::message("text").kind(),
        AgentOperationKind::SendMessage
    );
    assert_eq!(
        AgentCommand::Steer {
            input: AgentInput::text("text")
        }
        .kind(),
        AgentOperationKind::Steer
    );
}

#[test]
fn command_event_borrow_touches_only_the_first_retained_slot() {
    let message = json!({
        "type": "message",
        "metadata": {"original": "preserved"},
        "input": {
            "content": [
                {"type": "text", "text": "prefix"},
                {"type": "external_event", "context": {
                    "source_id": "source", "conversation_id": "c", "event_id": "first",
                    "reference": "r1", "payload": {"position": 1}
                }},
                {"type": "external_event", "context": {
                    "source_id": "source", "conversation_id": "c", "event_id": "second",
                    "reference": "r2", "payload": {"position": 2}
                }}
            ]
        }
    });
    let steer = json!({"type": "steer", "input": message["input"]});
    for mut expected in [message, steer] {
        let mut command = serde_json::from_value::<AgentCommand>(expected.clone()).unwrap();
        assert_eq!(command.external_event().unwrap().event_id, "first");
        command.external_event_mut().unwrap().reference = "replacement".into();
        if expected["type"] == "message" {
            expected["order"] = json!({"type": "append"});
        }
        expected["input"]["content"][1]["context"]["reference"] = json!("replacement");
        assert_eq!(serde_json::to_value(command).unwrap(), expected);
    }
    let mut plain = AgentCommand::message("ordinary");
    assert!(plain.external_event().is_none());
    assert!(plain.external_event_mut().is_none());
    let mut interrupt: AgentCommand = AgentCommand::Interrupt;
    assert!(interrupt.external_event().is_none());
    assert!(interrupt.external_event_mut().is_none());
}
