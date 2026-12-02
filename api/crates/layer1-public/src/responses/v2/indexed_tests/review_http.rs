use super::*;

#[tokio::test]
async fn parked_response_reads_and_buffered_frames_require_review() {
    let data = make({
        let mut kinds = beginning();
        kinds.push(message("unrelated output at reused turn"));
        kinds.push(AgentLogKind::TurnCompleted { turn_sequence: 3 });
        kinds
    })
    .await;
    let command_store = Arc::new(BindingStore {
        inner: data.store.clone(),
        bind_after_response_reads: 1,
        bound: AtomicBool::new(true),
        review_required: AtomicBool::new(false),
        response_reads: AtomicUsize::new(0),
    });
    let commands = layer2_core::sandbox::agent_io::AgentCommandService::new(
        command_store.clone(),
        data.access.clone(),
        Arc::new(Authority),
    );
    let router = crate::responses::v2::router(
        crate::responses::v2::ResponsesV2State::new(
            data.state.agent_page_origin.clone(),
            commands,
            data.reads.clone(),
        )
        .with_paged_events(true),
    );
    let response = router
        .clone()
        .oneshot(request(
            Method::POST,
            "/api/v2/responses",
            "owner-a",
            Some("review-buffered"),
            Some(json!({"conversation":"agt_indexed","input":"Hello","stream":true})),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let id = response.headers()["x-cma-response-id"]
        .to_str()
        .unwrap()
        .to_owned();
    let command = response.headers()["x-cma-command-id"]
        .to_str()
        .unwrap()
        .to_owned();
    let command_path = format!("/api/v2/commands/{command}");
    let response_path = format!("/api/v2/responses/{id}");
    let (status, ordinary) = crate::rest::agents_tests::json_response(
        &router,
        request(Method::GET, &command_path, "owner-a", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(ordinary.get("review_required").is_none());

    let mut body = response.into_body().into_data_stream();
    let first = events(&body.next().await.unwrap().unwrap());
    assert_eq!(first[0]["type"], "response.created");
    command_store.review_required.store(true, Ordering::SeqCst);

    let bytes = body.next().await.unwrap().unwrap();
    assert_eq!(events(&bytes)[0]["code"], "response_review_required");
    assert!(!String::from_utf8_lossy(&bytes)
        .lines()
        .any(|line| line.starts_with("id:")));
    assert!(body.next().await.is_none());

    let (status, parked) = crate::rest::agents_tests::json_response(
        &router,
        request(Method::GET, &command_path, "owner-a", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(parked["review_required"], true);
    assert_eq!(parked["status"], "in_progress");
    assert_eq!(parked["delivery"], "dispatch_fenced");
    assert_eq!(parked["receipt"], ordinary["receipt"]);

    let opens = data.source.counts.opens.load(Ordering::SeqCst);
    for suffix in [
        "",
        "/output?after=indexed%3A0",
        "/retained-output",
        "/events?starting_after=0",
    ] {
        let (status, problem) = crate::rest::agents_tests::json_response(
            &router,
            request(
                Method::GET,
                &format!("{response_path}{suffix}"),
                "owner-a",
                None,
                None,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT, "{suffix}: {problem}");
        assert_eq!(problem["error"]["code"], "response_review_required");
    }
    let mut resume = request(
        Method::GET,
        &format!("{response_path}/events"),
        "owner-a",
        None,
        None,
    );
    resume
        .headers_mut()
        .insert("last-event-id", "0".parse().unwrap());
    let (status, problem) = crate::rest::agents_tests::json_response(&router, resume).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(problem["error"]["code"], "response_review_required");
    let (status, problem) = crate::rest::agents_tests::json_response(
        &router,
        request(
            Method::GET,
            &format!("{response_path}/events?starting_after=broken"),
            "owner-a",
            None,
            None,
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(problem["error"]["code"], "invalid_replay_cursor");
    let (status, denied) = crate::rest::agents_tests::json_response(
        &router,
        request(Method::GET, &response_path, "other-owner", None, None),
    )
    .await;
    assert!(matches!(
        status,
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    ));
    assert_ne!(denied["error"]["code"], "response_review_required");

    assert_eq!(data.source.counts.opens.load(Ordering::SeqCst), opens);
    command_store.review_required.store(false, Ordering::SeqCst);
    data.source
        .counts
        .fail_binding
        .store(true, Ordering::SeqCst);
    let (status, problem) = crate::rest::agents_tests::json_response(
        &router,
        request(Method::GET, &response_path, "owner-a", None, None),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(problem["error"]["code"], "response_review_required");
    assert_eq!(data.source.counts.opens.load(Ordering::SeqCst), opens + 1);
    data.purge().await;
    let (status, denied) = crate::rest::agents_tests::json_response(
        &router,
        request(Method::GET, &response_path, "owner-a", None, None),
    )
    .await;
    assert!(matches!(
        status,
        StatusCode::FORBIDDEN | StatusCode::NOT_FOUND
    ));
    assert_ne!(denied["error"]["code"], "response_review_required");
}
