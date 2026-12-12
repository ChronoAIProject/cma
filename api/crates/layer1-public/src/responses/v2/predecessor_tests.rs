use super::*;
use layer2_core::sandbox::{store::AgentLogStore, AgentLogKind};

const PATH: &str = "/api/v2/agents/agt_fixture/responses";
const RECEIPT: &str = "/api/v2/agents/agt_fixture/responses/receipt";

fn input(turn: u64) -> Value {
    json!({"input":"Keep this draft.\nSecond line.", "stream":true, "after_turn_sequence":turn})
}

async fn publish(f: &Fixture, kinds: &[AgentLogKind], active: Option<u64>) {
    let id = AgentId("agt_fixture".into());
    let mut agent = f.store.get_agent(&id).await.unwrap().unwrap();
    let revision = agent.revision;
    for kind in kinds {
        let entry = f
            .store
            .append_agent_log(&id, layer2_core::now_rfc3339(), kind.clone())
            .await
            .unwrap();
        agent.conversation.last_seq = entry.seq;
    }
    agent.status = if active.is_some() {
        AgentStatus::Working
    } else {
        AgentStatus::Ready
    };
    agent.conversation.active_turn = active;
    agent.revision += 1;
    f.store.save_agent(revision, agent).await.unwrap();
}

fn start(turn_sequence: u64) -> AgentLogKind {
    AgentLogKind::TurnStarted {
        turn_sequence,
        origin_key: None,
        model: None,
    }
}

async fn interrupted() -> Fixture {
    let f = fixture().await;
    publish(
        &f,
        &[
            start(3),
            AgentLogKind::OwnerMessage {
                content: "Original".into(),
            },
            AgentLogKind::TurnInterrupted { turn_sequence: 3 },
        ],
        None,
    )
    .await;
    f
}

async fn send(f: &Fixture, key: &str, body: Value) -> axum::response::Response {
    f.router
        .clone()
        .oneshot(request(
            Method::POST,
            PATH,
            "owner-a",
            Some(key),
            Some(body),
        ))
        .await
        .unwrap()
}

async fn assert_stale(f: &Fixture) {
    let response = send(f, "same-key", input(3)).await;
    assert_eq!(
        response.status(),
        StatusCode::CONFLICT,
        "unseen successor must refuse fresh fallback before admission"
    );
    let bytes = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let problem: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(problem["error"]["code"], "agent_command_not_admissible");
    let (status, receipt) =
        read_json(&f.router, Method::POST, RECEIPT, "owner-a", Some(input(3))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        receipt.is_null(),
        "a refused fallback must leave no receipt"
    );
}

#[tokio::test]
async fn predecessor_guard_refuses_active_and_finished_unseen_successors() {
    let f = interrupted().await;
    publish(
        &f,
        &[
            start(6),
            AgentLogKind::OwnerMessage {
                content: "Other client".into(),
            },
        ],
        Some(6),
    )
    .await;
    assert_stale(&f).await;
    publish(
        &f,
        &[AgentLogKind::TurnCompleted { turn_sequence: 6 }],
        None,
    )
    .await;
    assert_stale(&f).await;
    assert_eq!(
        send(&f, "ordinary", json!({"input":"new intent","stream":true}))
            .await
            .status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn predecessor_guard_refuses_a_queued_unseen_successor() {
    let f = interrupted().await;
    assert_eq!(
        send(
            &f,
            "other-tab",
            json!({"input":"Other client","stream":true})
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_stale(&f).await;
}

#[tokio::test]
async fn predecessor_guard_stays_a_definite_refusal_when_the_queue_is_full() {
    let f = interrupted().await;
    let ordinary = json!({"input":"Other client","stream":true});
    for n in 0..MAX_COMMAND_QUEUE_CAPACITY {
        assert_eq!(
            send(&f, &format!("ordinary-{n}"), ordinary.clone())
                .await
                .status(),
            StatusCode::OK
        );
    }
    assert_stale(&f).await;
    assert_eq!(
        send(&f, "overflow", ordinary).await.status(),
        StatusCode::TOO_MANY_REQUESTS
    );
}

#[tokio::test]
async fn predecessor_guard_admits_once_after_answerless_interrupt_and_recovers_after_progress() {
    let f = interrupted().await;
    let (left, right) = tokio::join!(send(&f, "left", input(3)), send(&f, "right", input(3)));
    let (key, accepted, refused) = if left.status().is_success() {
        ("left", left, right)
    } else {
        ("right", right, left)
    };
    assert_eq!(accepted.status(), StatusCode::OK);
    assert_eq!(
        refused.status(),
        StatusCode::CONFLICT,
        "only one fresh key may win the predecessor"
    );
    let command = accepted.headers()["x-cma-command-id"].to_str().unwrap();
    let response = accepted.headers()["x-cma-response-id"].to_str().unwrap();
    let stored = f
        .store
        .get_command(&layer2_core::ids::AgentCommandId(command.into()))
        .await
        .unwrap()
        .unwrap();
    let wire = serde_json::to_value(&stored.receipt.envelope.command).unwrap();
    assert_eq!(
        wire["order"],
        json!({"type":"after_turn","turn_sequence":3})
    );
    assert_eq!(
        stored.receipt.envelope.command,
        serde_json::from_value(wire).unwrap()
    );
    publish(
        &f,
        &[
            start(6),
            AgentLogKind::OwnerMessage {
                content: "Later".into(),
            },
            AgentLogKind::TurnCompleted { turn_sequence: 6 },
        ],
        None,
    )
    .await;
    let retry = send(&f, key, input(3)).await;
    assert_eq!(retry.status(), StatusCode::OK);
    assert_eq!(retry.headers()["x-cma-command-id"], command);
    assert_eq!(retry.headers()["x-cma-response-id"], response);
    let (status, receipt) = fixtures::json_response(
        &f.router,
        request(Method::POST, RECEIPT, "owner-a", Some(key), Some(input(3))),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["receipt"]["command_id"], command);
    assert_eq!(receipt["receipt"]["response_id"], response);
    assert_eq!(
        send(&f, key, input(6)).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn predecessor_guard_requires_a_positive_integral_turn_and_one_condition() {
    let f = fixture().await;
    let mut forms = vec![];
    for value in [
        Value::Null,
        json!(0),
        json!(-1),
        json!(1.5),
        json!("3"),
        json!(u64::MAX),
    ] {
        let mut body = input(3);
        body["after_turn_sequence"] = value;
        forms.push(body);
    }
    let mut mixed = input(3);
    mixed["answer_context"] = json!({"turn_sequence":3,"answer_sequence":5});
    forms.push(mixed);
    for body in forms {
        let (status, error) = read_json(&f.router, Method::POST, PATH, "owner-a", Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error["error"]["code"], "invalid_after_turn_sequence");
    }
}
