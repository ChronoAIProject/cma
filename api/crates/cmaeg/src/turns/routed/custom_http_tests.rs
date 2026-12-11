use super::{custom_http_fixture::App, Phase, TargetState};

#[tokio::test]
async fn public_custom_waiter_receives_terminal_funding_refusal_from_put_and_post() {
    use std::time::Duration;

    for during_preparation in [true, false] {
        let mut app = App::new(true).await;
        let problem = super::provider_start_tests::funding_problem().to_string();
        {
            let mut memory = app.provider.memory.lock().unwrap();
            if during_preparation {
                memory.config.conversation_status = 402;
                memory.config.conversation_problem = Some(problem);
            } else {
                memory.config.post_status = 402;
                memory.config.post_error_body = Some(problem);
            }
        }
        let body = app.event("synthetic-funding-refusal").to_string();
        let response = app.request(body.clone(), true).send().await.unwrap();
        assert_eq!(response.status(), 200);
        let stream = tokio::time::timeout(Duration::from_secs(3), response.text())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stream.matches("event: cmaeg.failed").count(), 1);
        assert!(stream.contains("sandbox_funding_restricted"));
        assert!(stream.contains("402"));
        assert!(!stream.contains("event: cmaeg.completed"));
        assert!(app.waiters.is_empty());

        let response = app.request(body, false).send().await.unwrap();
        assert!(response.status().is_success());
        app.drain().await;
        let plans = app.plans().await;
        assert_eq!(plans.len(), 1);
        let (state, _) = app
            .journal
            .read::<TargetState>(&plans[0].targets[0].id)
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(state.phase, Phase::Refused { code } if code == "sandbox_funding_restricted")
        );
        let seen = app.provider.seen();
        let methods: Vec<_> = seen.iter().map(|request| request.method.as_str()).collect();
        let expected: &[&str] = if during_preparation {
            &["PUT"]
        } else {
            &["PUT", "POST"]
        };
        assert_eq!(methods, expected);
    }
}

#[tokio::test]
async fn public_media_stream_negotiation_rejects_nonstream_or_invalid_queries_before_admission() {
    let mut app = App::new(true).await;
    for query in [
        "media_responses=true",
        "media_responses=false",
        "mode=stream&media_responses=invalid",
        "mode=stream&media_responses=true&media_responses=false",
    ] {
        let response = app
            .request(app.event("invalid-media-query").to_string(), false)
            .query(
                &reqwest::Url::parse(&format!("https://fixture.invalid/?{query}"))
                    .unwrap()
                    .query_pairs()
                    .into_owned()
                    .collect::<Vec<_>>(),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{query}");
    }
    app.drain().await;
    assert!(app.plans().await.is_empty());
    assert!(app.provider.seen().is_empty());
    assert!(app.waiters.is_empty());
}

#[tokio::test]
async fn public_media_stream_option_does_not_change_nonmedia_events() {
    let mut app = App::new(true).await;
    for enabled in [false, true] {
        let response = app
            .request(
                app.event(&format!("media-option-{enabled}")).to_string(),
                true,
            )
            .query(&[("media_responses", enabled)])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        let stream = response.text().await.unwrap();
        assert_eq!(
            stream.matches("event: cmaeg.completed").count(),
            1,
            "{stream}"
        );
        assert!(!stream.contains("cmaeg.response.completed"), "{stream}");
        assert!(!stream.contains("cmaeg.media."), "{stream}");
    }
    app.drain().await;
}

#[tokio::test]
async fn public_custom_http_stream_runs_real_routed_provider_and_closes_on_completion() {
    let mut app = App::new(true).await;
    let body = app.event("http-stream").to_string();
    let response = app.request(body.clone(), true).send().await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let stream = response.text().await.unwrap();
    assert!(stream.contains("event: cmaeg.text.delta"), "{stream}");
    assert!(stream.contains("hello "), "{stream}");
    assert!(stream.contains("world"), "{stream}");
    assert_eq!(
        stream.matches("event: cmaeg.completed").count(),
        1,
        "{stream}"
    );
    assert!(!stream.contains("cmaeg.failed"), "{stream}");
    app.drain().await;
    assert!(app.waiters.is_empty());
    let plans = app.plans().await;
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].source_body, body.as_bytes());
    let state = app
        .journal
        .read::<TargetState>(&plans[0].targets[0].id)
        .await
        .unwrap()
        .unwrap()
        .0;
    assert!(matches!(state.phase, Phase::Completed { .. }));
    let seen = app.provider.seen();
    assert_eq!(
        seen.iter()
            .filter(|request| request.method == "POST")
            .count(),
        1
    );
    let post: serde_json::Value = serde_json::from_slice(
        &seen
            .iter()
            .find(|request| request.method == "POST")
            .unwrap()
            .body,
    )
    .unwrap();
    assert_eq!(
        post["event_context"]["activity"]["source"]["type"],
        "custom"
    );
    assert!(post["input"].to_string().contains("passed"));
    let activity = app
        .activity
        .latest(
            &plans[0].identity.owner,
            plans[0].identity.record_id.as_str(),
        )
        .await
        .unwrap();
    assert_eq!(activity.items.len(), 1);
    assert_eq!(
        activity.items[0].event_id,
        plans[0].identity.event_id.as_str()
    );
    let consumer = &activity.items[0].consumers[0];
    assert_eq!(consumer.state, crate::activity::ConsumerState::Completed);
    assert!(
        consumer.dispatched_at.is_some()
            && consumer.accepted_at.is_some()
            && consumer.produced_at.is_some()
            && consumer.completed_at.is_some()
    );
    assert!(consumer.agent_id.is_some() && consumer.response_id.is_some());
    assert!(consumer
        .deliveries
        .iter()
        .any(|d| d.outcome == "buffered" && d.confirmed_at.is_none()));
}

#[tokio::test]
async fn public_custom_stream_closes_even_when_auto_final_is_disabled() {
    let mut app = App::new(false).await;
    let response = app
        .request(app.event("http-no-final").to_string(), true)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let stream = response.text().await.unwrap();
    assert_eq!(
        stream.matches("event: cmaeg.completed").count(),
        1,
        "{stream}"
    );
    app.drain().await;
    assert!(app.waiters.is_empty());
}

#[tokio::test]
async fn public_custom_authentication_failure_does_not_admit_or_contact_provider() {
    let mut app = App::new(true).await;
    let response = reqwest::Client::new()
        .post(&app.url)
        .header("content-type", "application/cloudevents+json")
        .body(app.event("unauthenticated").to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 401);
    app.drain().await;
    assert!(app.plans().await.is_empty());
    assert!(app.records.memory.rows.lock().unwrap().is_empty());
    assert!(app.provider.seen().is_empty());
    assert!(app.waiters.is_empty());
}

#[tokio::test]
async fn public_custom_http_stream_refuses_immediately_when_binding_is_retired_or_missing() {
    for (status, code) in [
        (409, "binding_resources_unavailable"),
        (404, "binding_not_found"),
    ] {
        let mut app = App::new(true).await;
        {
            let mut memory = app.provider.memory.lock().unwrap();
            memory.config.conversation_status = status;
            memory.config.conversation_problem =
                Some(serde_json::json!({"code": code}).to_string());
        }
        let response = app
            .request(app.event(&format!("retired-{status}")).to_string(), true)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        let stream = tokio::time::timeout(std::time::Duration::from_secs(3), response.text())
            .await
            .expect("terminal refusal must close the stream without looping")
            .unwrap();
        assert_eq!(stream.matches("event: cmaeg.failed").count(), 1, "{stream}");
        assert!(stream.contains(code), "{stream}");
        assert!(!stream.contains("event: cmaeg.completed"), "{stream}");
        app.drain().await;
        assert!(app.waiters.is_empty());
        let plans = app.plans().await;
        assert_eq!(plans.len(), 1);
        let state = app
            .journal
            .read::<TargetState>(&plans[0].targets[0].id)
            .await
            .unwrap()
            .unwrap()
            .0;
        assert!(
            matches!(&state.phase, Phase::Refused { code: observed } if observed == code),
            "unexpected phase: {:?}",
            state.phase
        );
        let seen = app.provider.seen();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].method, "PUT");
    }
}
