#[path = "commands_tests/approvals.rs"]
mod approvals;
#[path = "commands_tests/binding.rs"]
mod binding;
#[path = "commands_tests/execution.rs"]
mod execution;
#[path = "commands_tests/faults.rs"]
mod faults;
#[path = "commands_tests/fixtures.rs"]
mod fixtures;
#[path = "commands_tests/observation.rs"]
mod observation;
#[path = "commands_tests/refusals.rs"]
mod refusals;
use axum::http::StatusCode;
use fixtures::*;
use layer2_core::sandbox::agent_io::{AgentCommand, AgentInput, AgentInputOrder};
use serde_json::json;
use tower::ServiceExt;

#[tokio::test]
async fn agui_working_input_reserves_a_message_before_any_runtime_call() {
    let f = fixture(true).await;
    let request = request(
        AGUI,
        Some("queued-input"),
        json!({"threadId":ID,"runId":"correlation",
        "messages":[{"role":"user","content":"Next turn"}]}),
    );
    let task = tokio::spawn(f.router.clone().oneshot(request));
    let commands = admitted(&f).await;
    task.abort();
    assert_eq!(
        commands.len(),
        1,
        "the protocol must reserve common work before dispatch"
    );
    assert_eq!(
        commands[0].receipt.envelope.command,
        AgentCommand::message("Next turn")
    );
    assert!(
        f.runtime.0.lock().unwrap().is_empty(),
        "the HTTP handler must not steer or send"
    );
    assert!(commands[0].work.dispatch.is_none());
}

#[tokio::test]
async fn responses_first_input_reserves_its_linear_condition_before_any_runtime_call() {
    let f = fixture(false).await;
    let request = request(
        RESPONSES,
        Some("first-input"),
        json!({"conversation":ID,"stream":true,
        "input":"First turn","model":"accepted-but-ignored","metadata":{"tag":"kept"}}),
    );
    let task = tokio::spawn(f.router.clone().oneshot(request));
    let commands = admitted(&f).await;
    task.abort();
    assert_eq!(
        commands.len(),
        1,
        "the protocol must reserve common work before dispatch"
    );
    assert_eq!(
        commands[0].receipt.envelope.command,
        AgentCommand::Message {
            input: AgentInput::text("First turn"),
            order: AgentInputOrder::AfterTurn {
                turn_sequence: None
            },
            metadata: [("tag".into(), "kept".into())].into(),
        }
    );
    assert!(
        f.runtime.0.lock().unwrap().is_empty(),
        "only the common worker may send"
    );
    assert!(commands[0].work.dispatch.is_none());
}

#[tokio::test]
async fn legacy_message_replays_refuse_changed_input_with_the_original_key() {
    for (path, original, changed) in [
        (
            AGUI,
            json!({"threadId": ID, "messages": [{"role": "user", "content": "Original"}]}),
            json!({"threadId": ID, "messages": [{"role": "user", "content": "Changed"}]}),
        ),
        (
            RESPONSES,
            json!({"conversation": ID, "stream": true, "input": "Original"}),
            json!({"conversation": ID, "stream": true, "input": "Changed"}),
        ),
    ] {
        let f = fixture(false).await;
        let key = Some("legacy-message-replay");
        let task = tokio::spawn(f.router.clone().oneshot(request(path, key, original)));
        let commands = admitted(&f).await;
        task.abort();
        assert_eq!(commands.len(), 1, "{path}");

        let replay_paths = match path {
            AGUI => &[AGUI, "/api/v1/agui/run/receipt"][..],
            _ => &[RESPONSES][..],
        };
        for &replay_path in replay_paths {
            let (status, problem) = crate::rest::agents_tests::json_response(
                &f.router,
                request(replay_path, key, changed.clone()),
            )
            .await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{replay_path}");
            assert_eq!(problem["code"], "idempotency_key_reused", "{replay_path}");
        }
        assert_eq!(admitted(&f).await, commands, "{path}");
        assert!(f.runtime.0.lock().unwrap().is_empty(), "{path}");
    }
}
