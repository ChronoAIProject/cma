use crate::rest::agents_tests::{
    conversation_fixture, insert_agent, json_response, request, seeded_agent,
};
use axum::http::{Method, StatusCode};
use layer2_core::sandbox::AgentStatus;

#[tokio::test]
async fn owned_agents_receive_typed_501_without_attachment_tickets() {
    let (state, store) = conversation_fixture().await;
    insert_agent(
        &store,
        seeded_agent("agt_terminal", AgentStatus::Ready, 2, None),
        vec![],
    )
    .await;
    let router = crate::pty::router(state.reads);
    let (status, body) = json_response(
        &router,
        request(
            Method::GET,
            "/api/v1/agents/agt_terminal/terminal",
            "owner-a",
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(body["code"], "capability_unsupported");
    assert_eq!(body["capability"], "terminal");
    let (status, _) = json_response(
        &router,
        request(
            Method::GET,
            "/api/v1/agents/agt_terminal/terminal",
            "owner-b",
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
