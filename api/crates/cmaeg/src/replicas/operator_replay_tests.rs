use super::*;
use crate::replicas::drain::{Control as Drain, PATH as DRAIN};

#[tokio::test]
async fn consumed_drain_ticket_cannot_replay_on_another_instance_or_recreated_process() {
    let keys = keys();
    let a = drain(keys.clone());
    let issued = challenge(&a.router(true), &keys, DRAIN).await;
    let token = ticket_v2(
        &keys,
        ORIGIN,
        DRAIN,
        b"",
        time::OffsetDateTime::now_utc().unix_timestamp(),
        &issued,
    )
    .unwrap();
    for status in [StatusCode::NO_CONTENT, StatusCode::UNAUTHORIZED] {
        let (_, response) = captured(&a.router(true), request(DRAIN, &token, b"")).await;
        assert_eq!(response.status(), status);
        assert!(a.is_draining());
    }
    for port in [8091, 8090] {
        let b = Drain::new(
            keys.clone(),
            crate::turns::TurnTracker::new(crate::http::readiness::Readiness::initialized()),
            port,
            ORIGIN,
        );
        let (_, response) = captured(&b.router(true), request(DRAIN, &token, b"")).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(!b.is_draining());
    }
    drop(a);
    let recreated = drain(keys);
    let (_, response) = captured(&recreated.router(true), request(DRAIN, &token, b"")).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(!recreated.is_draining());
    assert!(time::OffsetDateTime::now_utc().unix_timestamp() < issued.expires_at);
}

#[tokio::test]
async fn consumed_unresolved_ticket_cannot_replay_on_another_instance_or_recreated_process() {
    let keys = keys();
    let (a, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    let body = command("list");
    let issued = challenge(&a, &keys, PATH).await;
    let token = ticket_v2(
        &keys,
        ORIGIN,
        PATH,
        &body,
        time::OffsetDateTime::now_utc().unix_timestamp(),
        &issued,
    )
    .unwrap();
    for status in [StatusCode::OK, StatusCode::UNAUTHORIZED] {
        let (_, response) = captured(&a, request(PATH, &token, &body)).await;
        assert_eq!(response.status(), status);
        assert_eq!(execution.calls.lock().unwrap().len(), 1);
    }
    let (b, execution_b) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    let (_, response) = captured(&b, request(PATH, &token, &body)).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(execution_b.calls.lock().unwrap().is_empty());
    drop((a, execution));
    let (recreated, execution) = unresolved(keys, Ok(serde_json::json!({})));
    let (_, response) = captured(&recreated, request(PATH, &token, &body)).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(execution.calls.lock().unwrap().is_empty());
    assert!(time::OffsetDateTime::now_utc().unix_timestamp() < issued.expires_at);
}

#[tokio::test]
async fn fabricated_nonce_mismatched_incarnation_and_cross_path_challenges_are_refused() {
    let keys = keys();
    let a = drain(keys.clone());
    let (unresolved, execution) = unresolved(keys.clone(), Ok(serde_json::json!({})));
    for (path, router, body) in [
        (DRAIN, a.router(true), vec![]),
        (PATH, unresolved.clone(), command("list")),
    ] {
        let issued = challenge(&router, &keys, path).await;
        for mismatch_incarnation in [false, true] {
            let mut forged = issued.clone();
            if mismatch_incarnation {
                forged.incarnation = *uuid::Uuid::new_v4().as_bytes();
            } else {
                forged.challenge = *uuid::Uuid::new_v4().as_bytes();
            }
            let token = ticket_v2(
                &keys,
                ORIGIN,
                path,
                &body,
                time::OffsetDateTime::now_utc().unix_timestamp(),
                &forged,
            )
            .unwrap();
            let (_, response) = captured(&router, request(path, &token, &body)).await;
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        }
    }
    let issued = challenge(&a.router(true), &keys, DRAIN).await;
    let body = command("list");
    let token = ticket_v2(
        &keys,
        ORIGIN,
        PATH,
        &body,
        time::OffsetDateTime::now_utc().unix_timestamp(),
        &issued,
    )
    .unwrap();
    let (_, response) = captured(&unresolved, request(PATH, &token, &body)).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(!a.is_draining());
    assert!(execution.calls.lock().unwrap().is_empty());

    // Even a shared verifier must enforce the challenge's stored path.
    let shared = unresolved
        .clone()
        .merge(crate::replicas::operator_challenge::router(
            execution.auth.v2.clone(),
            crate::replicas::drain::CHALLENGE_PATH,
            DRAIN,
        ));
    let issued = challenge(&shared, &keys, DRAIN).await;
    let token = ticket_v2(
        &keys,
        ORIGIN,
        PATH,
        &body,
        time::OffsetDateTime::now_utc().unix_timestamp(),
        &issued,
    )
    .unwrap();
    let (_, response) = captured(&shared, request(PATH, &token, &body)).await;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(execution.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn concurrent_route_replays_consume_the_challenge_exactly_once() {
    let keys = keys();
    let a = drain(keys.clone());
    let token = sign(&a.router(true), &keys, DRAIN, b"").await;
    let mut tasks = tokio::task::JoinSet::new();
    for _ in 0..16 {
        let router = a.router(true);
        let req = request(DRAIN, &token, b"");
        tasks.spawn(async move { router.oneshot(req).await.unwrap().status() });
    }
    let mut accepted = 0;
    while let Some(result) = tasks.join_next().await {
        match result.unwrap() {
            StatusCode::NO_CONTENT => accepted += 1,
            status => assert_eq!(status, StatusCode::UNAUTHORIZED),
        }
    }
    assert_eq!(accepted, 1);
    assert!(a.is_draining());
}
