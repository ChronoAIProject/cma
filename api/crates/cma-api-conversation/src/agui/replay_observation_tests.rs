use super::*;
use crate::{
    observation_test_support::{attach, custody},
    rest::agents_tests::{authorized_conversation_fixture, insert_agent, seeded_agent},
};
use futures_util::StreamExt;
use cma_conversation_service::agent_observation::observation_scope;
use std::sync::atomic::Ordering;

#[tokio::test]
async fn shared_replay_matches_wire_and_resumes_between_text_frames() {
    let (state, store) = authorized_conversation_fixture().await;
    let mut state = state.with_bounded_replay(true);
    let agent = seeded_agent("agt_observe", AgentStatus::Ready, 6, None);
    insert_agent(
        &store,
        agent.clone(),
        vec![
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: 3,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "input".into(),
            },
            AgentLogKind::AgentMessage {
                content: "😀".repeat(100_000),
            },
            AgentLogKind::TurnCompleted { turn_sequence: 3 },
        ],
    )
    .await;
    let caller = Caller::new(
        agent.owner.clone(),
        layer2_core::Authorization::new([layer2_core::Capability::UseOwnSandboxes]),
    );
    let legacy = open(
        state.clone(),
        caller.clone(),
        agent.id.clone(),
        0,
        false,
        None,
        None,
    )
    .await;
    let expected = axum::body::to_bytes(legacy.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    (state.reads, _) = attach(&state.reads, store);
    let response = observation_scope(
        custody(&agent),
        open(
            state.clone(),
            caller.clone(),
            agent.id.clone(),
            0,
            false,
            None,
            None,
        ),
    )
    .await;
    let mut body = response.into_body().into_data_stream();
    let mut wire = Vec::new();
    let mut acknowledged = 0;
    while let Some(frame) = body.next().await {
        let frame = frame.unwrap();
        let text = std::str::from_utf8(&frame).unwrap();
        if let Some(id) = text.lines().find_map(|line| line.strip_prefix("id: ")) {
            acknowledged = id.parse().unwrap();
        }
        wire.extend_from_slice(&frame);
        if text.contains("TEXT_MESSAGE_CONTENT") && text.contains("msg_5") {
            break;
        }
    }
    assert_eq!(acknowledged, 4);
    drop(body);
    let resumed = observation_scope(
        custody(&agent),
        open(
            state.clone(),
            caller.clone(),
            agent.id.clone(),
            acknowledged,
            false,
            None,
            None,
        ),
    )
    .await;
    let resumed = axum::body::to_bytes(resumed.into_body(), 8 * 1024 * 1024)
        .await
        .unwrap();
    let resumed = std::str::from_utf8(&resumed).unwrap();
    assert!(resumed.contains("TEXT_MESSAGE_START") && resumed.contains("TEXT_MESSAGE_END"));
    let complete = observation_scope(
        custody(&agent),
        open(state, caller, agent.id.clone(), 0, false, None, None),
    )
    .await;
    assert_eq!(
        axum::body::to_bytes(complete.into_body(), 8 * 1024 * 1024)
            .await
            .unwrap(),
        expected
    );
    assert!(expected.starts_with(&wire));
}

#[tokio::test]
async fn shared_owner_replay_fences_buffered_frames_after_deletion_or_read_timeout() {
    for deleted in [false, true] {
        let (state, store) = authorized_conversation_fixture().await;
        let mut state = state.with_bounded_replay(true);
        let agent = seeded_agent("agt_observe_failure", AgentStatus::Ready, 6, None);
        insert_agent(
            &store,
            agent.clone(),
            vec![
                AgentLogKind::TurnStarted {
                    model: None,
                    turn_sequence: 3,
                    origin_key: None,
                },
                AgentLogKind::OwnerMessage {
                    content: "input".into(),
                },
                AgentLogKind::AgentMessage {
                    content: "retained output".into(),
                },
                AgentLogKind::TurnCompleted { turn_sequence: 3 },
            ],
        )
        .await;
        let (reads, facts) = attach(&state.reads, store.clone());
        state.reads = reads;
        let caller = Caller::new(
            agent.owner.clone(),
            layer2_core::Authorization::new([layer2_core::Capability::UseOwnSandboxes]),
        );
        let response = observation_scope(
            custody(&agent),
            open(state, caller, agent.id.clone(), 0, false, None, None),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        let mut body = response.into_body().into_data_stream();
        let first = body.next().await.unwrap().unwrap();
        assert!(!std::str::from_utf8(&first).unwrap().contains("RUN_ERROR"));
        if deleted {
            // Mongo coverage removes the retained row; a terminal Deleted
            // status alone intentionally preserves owner-visible history.
            facts.missing.store(true, Ordering::SeqCst);
        } else {
            facts.unavailable.store(true, Ordering::SeqCst);
        }
        // Resume immediately: neither owner path nor a buffered page may use
        // the earlier observation as authority for its next frame.
        assert!(body.next().await.is_none_or(|frame| frame.is_err()));
    }
}

#[tokio::test]
async fn capacity_control_fallback_replays_durable_history_with_fresh_authority() {
    use cma_conversation_service::agent_observation::durable_read_scope;
    let (state, store) = authorized_conversation_fixture().await;
    let mut state = state.with_bounded_replay(true);
    let agent = seeded_agent("agt_control_fallback", AgentStatus::Ready, 6, None);
    insert_agent(
        &store,
        agent.clone(),
        vec![
            AgentLogKind::TurnStarted {
                model: None,
                turn_sequence: 3,
                origin_key: None,
            },
            AgentLogKind::OwnerMessage {
                content: "input".into(),
            },
            AgentLogKind::AgentMessage {
                content: "retained output".into(),
            },
            AgentLogKind::TurnCompleted { turn_sequence: 3 },
        ],
    )
    .await;
    let owner = Caller::new(
        agent.owner.clone(),
        layer2_core::Authorization::new([layer2_core::Capability::UseOwnSandboxes]),
    );
    let expected = open(
        state.clone(),
        owner.clone(),
        agent.id.clone(),
        0,
        false,
        Some(3),
        None,
    )
    .await;
    let expected = axum::body::to_bytes(expected.into_body(), 16 * 1024)
        .await
        .unwrap();
    (state.reads, _) = attach(&state.reads, store);
    let missing_route = open(
        state.clone(),
        owner.clone(),
        agent.id.clone(),
        0,
        false,
        Some(3),
        None,
    )
    .await;
    assert_eq!(
        missing_route.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "ordinary reads still require read custody"
    );
    let response = durable_read_scope(open(
        state.clone(),
        owner,
        agent.id.clone(),
        0,
        false,
        Some(3),
        None,
    ))
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        axum::body::to_bytes(response.into_body(), 16 * 1024)
            .await
            .unwrap(),
        expected
    );
    let foreign = Caller::new(
        layer2_core::SubjectId::new("foreign"),
        layer2_core::Authorization::new([layer2_core::Capability::UseOwnSandboxes]),
    );
    let response =
        durable_read_scope(open(state, foreign, agent.id, 0, false, Some(3), None)).await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    let body = axum::body::to_bytes(response.into_body(), 16 * 1024)
        .await
        .unwrap();
    let text = std::str::from_utf8(&body).unwrap();
    assert!(!text.contains("retained output") && !text.contains("RUN_ERROR"));
}

#[derive(Default)]
struct UnavailableLiveSource(std::sync::atomic::AtomicUsize);

impl layer2_core::sandbox::AgentLiveSource for UnavailableLiveSource {
    fn subscribe(&self, _: &AgentId) -> Option<AgentLiveSubscription> {
        None
    }

    fn try_subscribe(
        &self,
        _: &AgentId,
    ) -> Result<Option<AgentLiveSubscription>, layer2_core::sandbox::AgentLiveError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(layer2_core::sandbox::AgentLiveError::Unavailable)
    }
}

#[tokio::test]
async fn finite_public_replay_uses_durable_pages_without_live_admission() {
    use axum::{body::Body, http::Request};
    use layer2_core::{Authorization, Capability, SubjectId};
    use std::sync::Arc;
    use tower::ServiceExt;

    let (peer, store) = authorized_conversation_fixture().await;
    let agent = seeded_agent("agt_finite_peer", AgentStatus::Ready, 205, None);
    let mut history = vec![
        AgentLogKind::TurnStarted {
            model: None,
            turn_sequence: 3,
            origin_key: None,
        },
        AgentLogKind::OwnerMessage {
            content: "first input".into(),
        },
    ];
    history.resize(
        202,
        AgentLogKind::AgentMessage {
            content: "durable output".into(),
        },
    );
    history.push(AgentLogKind::TurnCompleted { turn_sequence: 3 });
    insert_agent(&store, agent.clone(), history).await;

    let (reads, facts) = attach(&peer.reads, store.clone());
    facts.unavailable.store(true, Ordering::SeqCst);
    let live = Arc::new(UnavailableLiveSource::default());
    let recorder = layer2_core::sandbox::DurableAgentUpdateRecorder::new(store);
    recorder.install_live_source(live.clone());
    let mut peer = peer.with_bounded_replay(true).with_updates(recorder);
    peer.reads = reads;
    let peer = crate::agui::router(peer);
    let request = |caller: SubjectId, coordinates: &str| {
        peer.clone().oneshot(
            Request::get(format!(
                "/api/v1/agui/events?thread_id={}&{coordinates}",
                agent.id
            ))
            .extension(crate::AuthenticatedSubject(caller))
            .extension(Authorization::new([Capability::UseOwnSandboxes]))
            .body(Body::empty())
            .unwrap(),
        )
    };

    let response = request(agent.owner.clone(), "starting_after=0&follow=false")
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let body = tokio::time::timeout(
        Duration::from_secs(10),
        axum::body::to_bytes(response.into_body(), 1024 * 1024),
    )
    .await
    .expect("finite replay must reach EOF")
    .unwrap();
    let wire = std::str::from_utf8(&body).unwrap();
    let ids: Vec<u64> = wire
        .lines()
        .filter_map(|line| line.strip_prefix("id: "))
        .map(|value| value.parse().unwrap())
        .collect();
    assert_eq!(wire.matches("\"type\":\"RUN_STARTED\"").count(), 1);
    assert_eq!(wire.matches("\"type\":\"RUN_FINISHED\"").count(), 1);
    assert_eq!(ids.last(), Some(&205));
    assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(
        request(SubjectId::new("foreign"), "starting_after=0&follow=false")
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    let response = request(agent.owner.clone(), "starting_after=206&follow=false")
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let body = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(problem["code"], "cursor_beyond_end");
    assert_eq!(live.0.load(Ordering::SeqCst), 0);

    for coordinates in ["starting_after=0", "starting_after=0&follow=true"] {
        assert_eq!(
            request(agent.owner.clone(), coordinates)
                .await
                .unwrap()
                .status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }
    assert_eq!(live.0.load(Ordering::SeqCst), 2);
}
