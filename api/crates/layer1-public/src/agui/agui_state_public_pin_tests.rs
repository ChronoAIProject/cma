use crate::agui::events::{project, project_bounded};
use axum::{
    body::to_bytes,
    response::{IntoResponse, Sse},
};
use futures_util::stream;
use layer2_core::{
    sandbox::{
        AgentAvailableCommand, AgentConfigOption, AgentLogEntry, AgentLogKind, FirstMessageDelivery,
    },
    AgentId,
};
use std::convert::Infallible;

async fn assert_frames(kind: AgentLogKind, expected: &[(&str, &str)]) {
    let entry = AgentLogEntry {
        agent_id: AgentId("agt_state".into()),
        seq: 42,
        appended_at: "2026-09-05T00:00:00Z".into(),
        kind,
    };
    let mut wire = String::new();
    for (index, (name, fields)) in expected.iter().enumerate() {
        wire.push_str(&format!(
            r#"data: {{"type":"{name}","threadId":"agt_state","runId":"3",{fields},"timestamp":"2026-09-05T00:00:00Z"}}"#
        ));
        // Only the final frame acknowledges this log entry.
        if index + 1 == expected.len() {
            wire.push_str("\nid: 42");
        }
        wire.push_str("\n\n");
    }

    for (path, frames) in [
        ("replay", project(&entry, 3)),
        ("bounded replay", project_bounded(&entry, 3)),
    ] {
        let events = frames
            .into_iter()
            .map(|frame| Ok::<_, Infallible>(frame.sse()));
        let body = Sse::new(stream::iter(events)).into_response().into_body();
        let bytes = to_bytes(body, 4096).await.unwrap();
        assert_eq!(std::str::from_utf8(&bytes).unwrap(), wire, "{path}");
    }
}

#[tokio::test]
async fn reported_exit_code_keeps_its_custom_name_and_tool_id() {
    assert_frames(
        AgentLogKind::ToolExitCodeReported {
            call_id: "call-one".into(),
            exit_code: 17,
        },
        &[("CUSTOM", r#""name":"cma.tool_exit_code_reported","value":{"toolCallId":"call-one","exit_code":17}"#)],
    ).await;
}

#[tokio::test]
async fn available_commands_replace_the_command_list() {
    assert_frames(
        AgentLogKind::AvailableCommandsSet {
            commands: vec![AgentAvailableCommand {
                name: "explain".into(),
                description: "Explain this change".into(),
            }],
        },
        &[("STATE_DELTA", r#""delta":[{"op":"replace","path":"/availableCommands","value":[{"name":"explain","description":"Explain this change"}]}]"#)],
    ).await;
}

#[tokio::test]
async fn usage_distinguishes_cumulative_and_current_turn_counts() {
    assert_frames(
        AgentLogKind::UsageUpdated {
            input_tokens: 100,
            output_tokens: 23,
            context_used: 89,
            context_window: Some(1024),
            turn_sequence: Some(3),
            turn_input_tokens: 11,
            turn_output_tokens: 7,
        },
        &[("STATE_DELTA", concat!(
            r#""delta":[{"op":"replace","path":"/usage","value":{"inputTokens":100,"outputTokens":23,"contextUsed":89,"contextWindow":1024,"#,
            r#""currentTurn":{"turnSequence":3,"inputTokens":11,"outputTokens":7}}}]"#,
        ))],
    ).await;
}

#[tokio::test]
async fn mode_configuration_and_first_message_keep_their_replacement_paths() {
    assert_frames(
        AgentLogKind::ModeChanged {
            mode: "review".into(),
        },
        &[(
            "STATE_DELTA",
            r#""delta":[{"op":"replace","path":"/mode","value":"review"}]"#,
        )],
    )
    .await;
    assert_frames(
        AgentLogKind::ConfigOptionsSet {
            options: vec![AgentConfigOption {
                id: "effort".into(),
                name: "Effort".into(),
                kind: "select".into(),
            }],
        },
        &[("STATE_DELTA", r#""delta":[{"op":"replace","path":"/configOptions","value":[{"id":"effort","name":"Effort","kind":"select"}]}]"#)],
    ).await;
    assert_frames(
        AgentLogKind::FirstMessageChanged {
            state: FirstMessageDelivery::RecoveryRequired,
            recovery_generation: 2,
        },
        &[("STATE_DELTA", r#""delta":[{"op":"replace","path":"/firstMessage","value":{"state":"recovery_required","recoveryGeneration":2}}]"#)],
    ).await;
}

#[tokio::test]
async fn titles_keep_the_owner_override_separate() {
    assert_frames(
        AgentLogKind::TitleSet {
            title: "Generated".into(),
            source: "generated".into(),
        },
        &[(
            "STATE_DELTA",
            r#""delta":[{"op":"replace","path":"/title","value":"Generated"}]"#,
        )],
    )
    .await;
    assert_frames(
        AgentLogKind::TitleSet {
            title: "Chosen".into(),
            source: "owner_override".into(),
        },
        &[(
            "STATE_DELTA",
            r#""delta":[{"op":"replace","path":"/ownerTitle","value":"Chosen"}]"#,
        )],
    )
    .await;
}

#[tokio::test]
async fn approval_interrupt_precedes_add_and_both_patches_escape_the_same_pointer() {
    assert_frames(
        AgentLogKind::ApprovalRequested {
            approval_id: "a~/b".into(),
            action: Some("write".into()),
            detail: Some("Save file".into()),
            runtime_locator: None,
        },
        &[
            ("RUN_FINISHED", r#""outcome":{"type":"interrupt","interrupts":[{"id":"a~/b","reason":"cma:write","message":"Save file"}]}"#),
            ("STATE_DELTA", r#""delta":[{"op":"add","path":"/pendingApprovals/a~0~1b","value":{"id":"a~/b","reason":"cma:write","message":"Save file"}}]"#),
        ],
    ).await;
    assert_frames(
        AgentLogKind::ApprovalResolved {
            approval_id: "a~/b".into(),
            decision: "allow".into(),
        },
        &[(
            "STATE_DELTA",
            r#""delta":[{"op":"remove","path":"/pendingApprovals/a~0~1b"}]"#,
        )],
    )
    .await;
}
