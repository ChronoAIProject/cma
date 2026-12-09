use super::*;
use crate::{
    responses::v2::tests::openapi_contract_tests::{check_error, REPLAY},
    rest::openapi,
};
use axum::http::{header, HeaderValue};
use layer2_core::ids::AgentResponseId;

#[tokio::test]
async fn shared_indexed_future_cursor_matches_published_contract() {
    let mut completed = beginning();
    completed.extend([
        message("indexed replay answer"),
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Working,
            to: AgentStatus::Ready,
        },
    ]);
    let (fixture, source, _, custody, router) = setup_live(completed, None).await;
    let admitted = observation_scope(
        custody.clone(),
        router.clone().oneshot(request(
            Method::POST,
            "/api/v2/responses",
            "owner-a",
            Some("indexed-replay"),
            Some(json!({"conversation":"agt_indexed","input":"Hello","stream":true})),
        )),
    )
    .await
    .unwrap();
    assert_eq!(admitted.status(), StatusCode::OK);
    let id = AgentResponseId(
        admitted.headers()["x-cma-response-id"]
            .to_str()
            .unwrap()
            .to_owned(),
    );
    drop(admitted);
    let command = fixture
        .store
        .get_response_command(&id)
        .await
        .unwrap()
        .unwrap();
    let path = format!("/api/v2/responses/{id}/events");

    let valid = observation_scope(
        custody.clone(),
        router.clone().oneshot(request(
            Method::GET,
            &format!("{path}?starting_after=0"),
            "owner-a",
            None,
            None,
        )),
    )
    .await
    .unwrap();
    assert_eq!(valid.status(), StatusCode::OK);
    assert_eq!(valid.headers()[header::CONTENT_TYPE], "text/event-stream");
    let bytes = tokio::time::timeout(
        Duration::from_secs(4),
        axum::body::to_bytes(valid.into_body(), 64 * 1024),
    )
    .await
    .expect("indexed replay should finish")
    .unwrap();
    let frames = events(&bytes);
    let terminal = frames.last().unwrap();
    assert_eq!(terminal["type"], "response.completed");
    assert!(source.opens.load(Ordering::SeqCst) > 0);
    let future_cursor = terminal["sequence_number"].as_u64().unwrap() + 1;

    let by_query = request(
        Method::GET,
        &format!("{path}?starting_after={future_cursor}"),
        "owner-a",
        None,
        None,
    );
    let mut by_header = request(Method::GET, &path, "owner-a", None, None);
    by_header
        .headers_mut()
        .insert("last-event-id", HeaderValue::from(future_cursor));
    let full = serde_json::to_value(openapi::document()).unwrap();
    let scoped = openapi::agent_manager_document();
    for request in [by_query, by_header] {
        let response = observation_scope(custody.clone(), router.clone().oneshot(request))
            .await
            .unwrap();
        check_error(
            &[&full, &scoped],
            REPLAY,
            "get",
            response,
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_replay_cursor",
            Some("starting_after"),
        )
        .await;
    }
    assert_eq!(
        fixture.store.get_response_command(&id).await.unwrap(),
        Some(command)
    );
}
