use super::*;
use layer2_core::sandbox::{
    agent_observation::{observation_scope, AgentObservationAuthority, AgentObservationToken},
    AgentStatus,
};

#[path = "observation_recovery_fixture.rs"]
mod support;
use support::{append_turn_commit, setup_live};

#[path = "shared_indexed_replay.rs"]
mod shared_indexed_replay;

#[tokio::test]
async fn shared_queued_frame_recaptures_when_dispatch_binds_before_release() {
    let mut completed = beginning();
    completed.extend([
        message("answer from the bound turn"),
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Working,
            to: AgentStatus::Ready,
        },
    ]);
    let (_fixture, _, facts, custody, router) = setup_live(completed, None).await;
    // The first command batch supplies the queued record for page preparation.
    // The next batch reads the dispatch, just before that page is released.
    facts.read_queued_once.store(true, Ordering::SeqCst);
    let response = observation_scope(
        custody,
        router.oneshot(request(
            Method::POST,
            "/api/v2/responses",
            "owner-a",
            Some("bind-before-release"),
            Some(json!({
                "conversation": "agt_indexed",
                "input": "Hello",
                "stream": true
            })),
        )),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = tokio::time::timeout(
        Duration::from_secs(4),
        axum::body::to_bytes(response.into_body(), 256 * 1024),
    )
    .await
    .unwrap()
    .unwrap();
    let frames = events(&bytes);
    assert_eq!(frames[0]["type"], "response.created");
    assert_eq!(frames[1]["type"], "response.in_progress");
    for (sequence, frame) in frames.iter().enumerate() {
        assert_eq!(frame["sequence_number"], sequence);
        assert_ne!(frame["type"], "error");
    }
    assert_eq!(frames.last().unwrap()["type"], "response.completed");
    assert!(String::from_utf8_lossy(&bytes).contains("answer from the bound turn"));
}

#[tokio::test]
async fn stream_pages_recovers_multi_revision_advances_and_non_output_revisions() {
    for (label, commits, expected_terminal, expected_text) in [
        (
            "multi_revision_completion",
            vec![
                vec![AgentLogKind::AgentMessageDelta {
                    offset: 0,
                    content: "fast ".into(),
                }],
                vec![AgentLogKind::AgentMessageDelta {
                    offset: 5,
                    content: "multi-revision answer".into(),
                }],
                vec![
                    message("fast multi-revision answer"),
                    AgentLogKind::TurnCompleted { turn_sequence: 3 },
                    AgentLogKind::StatusChanged {
                        from: AgentStatus::Working,
                        to: AgentStatus::Ready,
                    },
                ],
            ],
            "response.completed",
            "fast multi-revision answer",
        ),
        (
            "multi_revision_cancellation",
            vec![
                vec![AgentLogKind::AgentMessageDelta {
                    offset: 0,
                    content: "partial ".into(),
                }],
                vec![AgentLogKind::AgentMessageDelta {
                    offset: 8,
                    content: "before cancel".into(),
                }],
                vec![
                    message("partial before cancel"),
                    AgentLogKind::TurnInterrupted { turn_sequence: 3 },
                    AgentLogKind::StatusChanged {
                        from: AgentStatus::Working,
                        to: AgentStatus::Ready,
                    },
                ],
            ],
            "response.incomplete",
            "partial before cancel",
        ),
    ] {
        let (_f, live_source, _facts, custody, router) =
            setup_live(beginning(), Some(commits)).await;
        let response = observation_scope(
            custody,
            router.oneshot(request(
                Method::POST,
                "/api/v2/responses",
                "owner-a",
                Some(label),
                Some(json!({
                    "conversation": "agt_indexed",
                    "input": "Hello",
                    "stream": true
                })),
            )),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{label}");
        let bytes = tokio::time::timeout(
            Duration::from_secs(4),
            axum::body::to_bytes(response.into_body(), 256 * 1024),
        )
        .await
        .expect("stream must finish cleanly")
        .unwrap();
        let frames = events(&bytes);
        assert!(
            frames.iter().all(|e| e["type"] != "error"),
            "{label}: unexpected error frames: {frames:?}"
        );
        assert!(
            String::from_utf8_lossy(&bytes).contains(expected_text),
            "{label}: missing assistant text"
        );
        assert_eq!(
            frames.last().unwrap()["type"],
            expected_terminal,
            "{label}: wrong terminal event"
        );
        assert!(live_source.opens.load(Ordering::SeqCst) >= 2, "{label}");
    }

    // Benign non-output metadata revision bump succeeds directly without recapture,
    // and GET /api/v2/responses/{id} recaptures on a verified CaptureAdvanced.
    let mut completed = beginning();
    completed.extend([
        message("non-output head answer"),
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Working,
            to: AgentStatus::Ready,
        },
    ]);
    let (_f, live_source, _facts, custody, router) = setup_live(completed, None).await;
    live_source.non_output_bump.store(true, Ordering::SeqCst);
    let response = observation_scope(
        custody.clone(),
        router.clone().oneshot(request(
            Method::POST,
            "/api/v2/responses",
            "owner-a",
            Some("non-output-bump"),
            Some(json!({
                "conversation": "agt_indexed",
                "input": "Hello",
                "stream": true
            })),
        )),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let id = response.headers()["x-cma-response-id"]
        .to_str()
        .unwrap()
        .to_owned();
    let bytes = tokio::time::timeout(
        Duration::from_secs(4),
        axum::body::to_bytes(response.into_body(), 256 * 1024),
    )
    .await
    .unwrap()
    .unwrap();
    let frames = events(&bytes);
    assert!(frames.iter().all(|e| e["type"] != "error"), "{frames:?}");
    assert_eq!(frames.last().unwrap()["type"], "response.completed");

    // Non-streaming GET recaptures cleanly when post-turn UsageUpdated advances head.
    *live_source.advance_commits.lock().unwrap() = Some(vec![vec![AgentLogKind::UsageUpdated {
        input_tokens: 5,
        cached_input_tokens: None,
        output_tokens: 7,
        context_used: 12,
        context_window: Some(128),
        turn_sequence: Some(3),
        turn_input_tokens: 5,
        turn_cached_input_tokens: None,
        turn_output_tokens: 7,
    }]]);
    let get = observation_scope(
        custody,
        router.oneshot(request(
            Method::GET,
            &format!("/api/v2/responses/{id}"),
            "owner-a",
            None,
            None,
        )),
    )
    .await
    .unwrap();
    assert_eq!(get.status(), StatusCode::OK);
    let body: Value = serde_json::from_slice(
        &axum::body::to_bytes(get.into_body(), 256 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(body["status"], "completed");
}

#[tokio::test]
async fn stream_pages_falls_back_to_durable_reads_on_unavailable_observation_paths() {
    for case in ["moved_placement", "cohort_error", "command_unavailable"] {
        let mut kinds = beginning();
        kinds.extend([
            message("recovered durable answer"),
            AgentLogKind::TurnCompleted { turn_sequence: 3 },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Ready,
            },
        ]);
        let (f, _live_source, facts, custody, router) = setup_live(kinds, None).await;
        match case {
            "moved_placement" => facts.moved.store(true, Ordering::SeqCst),
            "cohort_error" => facts.fail_fresh.store(true, Ordering::SeqCst),
            _ => facts.fail_commands.store(true, Ordering::SeqCst),
        }
        let response = observation_scope(
            custody.clone(),
            router.clone().oneshot(request(
                Method::POST,
                "/api/v2/responses",
                "owner-a",
                Some(case),
                Some(json!({
                    "conversation": "agt_indexed",
                    "input": "Hello",
                    "stream": true
                })),
            )),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{case}");
        let id = response.headers()["x-cma-response-id"]
            .to_str()
            .unwrap()
            .to_owned();
        let bytes = tokio::time::timeout(
            Duration::from_secs(4),
            axum::body::to_bytes(response.into_body(), 256 * 1024),
        )
        .await
        .expect("personal durable recovery must finish")
        .unwrap();
        let frames = events(&bytes);
        assert!(
            frames.iter().all(|e| e["type"] != "error"),
            "{case}: unexpected error frames: {frames:?}"
        );
        assert!(String::from_utf8_lossy(&bytes).contains("recovered durable answer"));
        assert_eq!(frames.last().unwrap()["type"], "response.completed");

        f.access
            .change_share(
                &context("owner-a"),
                Some("fixture-credential"),
                ShareCommand {
                    selector: ResourceSelector::Agent {
                        agent_id: f.agent.id.clone(),
                    },
                    change: ShareChange::Create {
                        target_org_id: SubjectId::new("org"),
                        mode: ShareMode::View,
                    },
                    expected_share_revision: None,
                    idempotency_key: format!("share-{case}"),
                },
            )
            .await
            .unwrap();
        let fresh_custody = AgentObservationAuthority::new(
            AgentObservationToken {
                agent_id: f.agent.id.clone(),
                created_at: f.agent.created_at.clone(),
                instance_id: "recovery-replica".into(),
                epoch: 2,
            },
            tokio::time::Instant::now() + Duration::from_secs(15),
        );
        let shared = observation_scope(
            fresh_custody,
            router.oneshot(request(
                Method::GET,
                &format!("/api/v2/responses/{id}/events"),
                "reader",
                None,
                None,
            )),
        )
        .await
        .unwrap();
        if shared.status() == StatusCode::OK {
            let bytes = tokio::time::timeout(
                Duration::from_secs(4),
                axum::body::to_bytes(shared.into_body(), 256 * 1024),
            )
            .await
            .unwrap()
            .unwrap();
            let frames = events(&bytes);
            assert_eq!(
                frames.last().unwrap()["code"],
                "response_observation_unavailable",
                "{case}: shared reader must fail closed"
            );
        } else {
            assert_eq!(shared.status(), StatusCode::SERVICE_UNAVAILABLE, "{case}");
        }
    }
}

#[tokio::test]
async fn mid_stream_placement_change_recovers_to_durable_history_without_dropping_stream() {
    let (f, _live_source, facts, custody, router) = setup_live(beginning(), None).await;
    let response = observation_scope(
        custody,
        router.oneshot(request(
            Method::POST,
            "/api/v2/responses",
            "owner-a",
            Some("mid-stream-moved"),
            Some(json!({
                "conversation": "agt_indexed",
                "input": "Hello",
                "stream": true
            })),
        )),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body().into_data_stream();
    let created = events(&body.next().await.unwrap().unwrap());
    assert_eq!(created[0]["type"], "response.created");
    let in_progress = events(&body.next().await.unwrap().unwrap());
    assert_eq!(in_progress[0]["type"], "response.in_progress");

    facts.moved.store(true, Ordering::SeqCst);
    append_turn_commit(
        &f.store,
        &f.agent.id,
        "2026-09-05T00:00:05Z",
        vec![
            message("mid-stream recovered text"),
            AgentLogKind::TurnCompleted { turn_sequence: 3 },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Ready,
            },
        ],
    )
    .await
    .unwrap();

    let mut collected = Vec::new();
    let mut wire = String::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(chunk) = body.next().await {
            let chunk = chunk.unwrap();
            wire.push_str(std::str::from_utf8(&chunk).unwrap());
            collected.extend(events(&chunk));
        }
    })
    .await
    .expect("mid-stream durable recovery must complete");
    assert!(
        collected.iter().all(|e| e["type"] != "error"),
        "unexpected error frames: {collected:?}"
    );
    assert!(wire.contains("mid-stream recovered text"), "{wire}");
    assert_eq!(collected.last().unwrap()["type"], "response.completed");
}

#[tokio::test]
async fn stream_pages_recovers_when_custody_ends_during_output_flight() {
    let mut kinds = beginning();
    kinds.extend([
        message("flight recovered answer"),
        AgentLogKind::TurnCompleted { turn_sequence: 3 },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Working,
            to: AgentStatus::Ready,
        },
    ]);
    let (_f, _live_source, facts, custody, router) = setup_live(kinds, None).await;
    *facts.revoke_on_output_generation.lock().unwrap() = Some(custody.clone());

    let response = observation_scope(
        custody,
        router.oneshot(request(
            Method::POST,
            "/api/v2/responses",
            "owner-a",
            Some("flight-custody-loss"),
            Some(json!({
                "conversation": "agt_indexed",
                "input": "Hello",
                "stream": true
            })),
        )),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = tokio::time::timeout(
        Duration::from_secs(4),
        axum::body::to_bytes(response.into_body(), 256 * 1024),
    )
    .await
    .expect("output_flight custody loss must recover")
    .unwrap();
    let frames = events(&bytes);
    assert!(frames.iter().all(|e| e["type"] != "error"), "{frames:?}");
    assert!(String::from_utf8_lossy(&bytes).contains("flight recovered answer"));
    assert_eq!(frames.last().unwrap()["type"], "response.completed");
}

#[tokio::test]
async fn stream_pages_still_fails_closed_on_true_store_corruption() {
    let (_f, live_source, _facts, custody, router) = setup_live(beginning(), None).await;
    live_source.fail_corrupt.store(true, Ordering::SeqCst);
    let response = observation_scope(
        custody,
        router.oneshot(request(
            Method::POST,
            "/api/v2/responses",
            "owner-a",
            Some("true-corruption"),
            Some(json!({
                "conversation": "agt_indexed",
                "input": "Hello",
                "stream": true
            })),
        )),
    )
    .await
    .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = tokio::time::timeout(
        Duration::from_secs(4),
        axum::body::to_bytes(response.into_body(), 256 * 1024),
    )
    .await
    .unwrap()
    .unwrap();
    let frames = events(&bytes);
    assert_eq!(
        frames.last().unwrap()["code"],
        "response_observation_unavailable"
    );
    assert_eq!(live_source.opens.load(Ordering::SeqCst), 1);
}
