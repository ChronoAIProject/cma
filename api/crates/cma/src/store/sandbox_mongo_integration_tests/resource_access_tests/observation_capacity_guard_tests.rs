use super::*;
use axum::{
    body::{to_bytes, Body},
    extract::Request,
    http::{header, HeaderMap, Method, StatusCode, Uri},
    response::Response,
};
use layer2_core::agent_ownership::OwnershipToken;
use std::future::{poll_fn, Future};
use tower::ServiceExt as _;

async fn replicas(f: &Fixture) -> (Vec<Server>, usize, OwnershipToken) {
    let (_, release) = watch::channel(true);
    let replicas = servers_with_capacity(
        f,
        crate::config::RelayCapacityConfig {
            control_limit: 1,
            observer_limit: 1,
            ..Default::default()
        },
        RunBarrier {
            entered: Arc::new(Notify::new()),
            release,
        },
    )
    .await;
    let destination = replicas[0]
        .observation
        .destination(&f.agent.id, &f.agent.created_at)
        .await
        .unwrap();
    let token = &destination.authority.token;
    let owner = usize::from(token.instance_id == "observation-1");
    let token = OwnershipToken {
        protocol: PROTOCOL_VERSION,
        agent_id: token.agent_id.clone(),
        instance_id: token.instance_id.clone(),
        epoch: token.epoch,
    };
    (replicas, owner, token)
}

fn wire_request(
    method: Method,
    uri: Uri,
    subject: &str,
    body: Vec<u8>,
    peer: Option<(&Server, &OwnershipToken)>,
) -> Request {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        format!("Bearer observer:{subject}").parse().unwrap(),
    );
    if method == Method::POST {
        headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
    }
    if let Some((sender, token)) = peer {
        headers = sender
            .relay
            .observation_fixture_headers(token, &method, &uri, headers, &body);
    }
    let mut request = Request::new(Body::from(body));
    *request.method_mut() = method;
    *request.uri_mut() = uri;
    *request.headers_mut() = headers;
    request
}

async fn assert_before_slots(
    f: &Fixture,
    receiver: &Server,
    request: Request,
    expected: StatusCode,
    lookups: u64,
) -> Response {
    f.meter.clear();
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    let handle = recorder.handle();
    let future = receiver.router.clone().oneshot(request);
    tokio::pin!(future);
    let response =
        poll_fn(|cx| metrics::with_local_recorder(&recorder, || future.as_mut().poll(cx)))
            .await
            .unwrap();
    let metrics = handle.render();
    assert!(
        !metrics.contains("cma_relay_acquisitions_total"),
        "{metrics}"
    );
    assert_eq!(response.status(), expected);
    let lookup = format!("log/{}/find", crate::store::agent_observation::COLLECTION);
    assert_eq!(
        f.meter
            .stats
            .lock()
            .unwrap()
            .commands
            .get(&lookup)
            .copied()
            .unwrap_or(0),
        lookups
    );
    response
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observer_submissions_check_current_command_permission_before_capacity_and_custody() {
    let mut f = Fixture::semantic(100).await;
    agents(&mut f, false, false).await;
    let retained_commands = f
        .store
        .agent_commands
        .count_documents(doc! {})
        .await
        .unwrap();
    let target = ResourceTarget::Sandbox {
        sandbox_id: f.agent.sandbox_id.clone(),
    };
    let snapshot = f.store.resource_access_snapshot(&target).await.unwrap();
    let share = f
        .store
        .mutate_share(super::super::super::super::mutation(
            &snapshot,
            "observation-mutation",
            ShareMode::OrgRoles,
        ))
        .await
        .unwrap();
    let (replicas, owner, token) = replicas(&f).await;
    let receiver = &replicas[owner];
    let sender = &replicas[1 - owner];
    let run: Uri = "/api/v1/agui/run".parse().unwrap();
    let submissions = [
        (
            run.clone(),
            serde_json::json!({"threadId": f.agent.id, "resume": [{"interruptId": "fixture"}]}),
            None,
        ),
        (
            run,
            serde_json::json!({"threadId": f.agent.id, "messages": [{"role": "user", "content": "fixture"}]}),
            None,
        ),
        (
            "/api/v2/responses".parse().unwrap(),
            serde_json::json!({"conversation": f.agent.id, "input": "fixture", "stream": true}),
            Some("response_forbidden"),
        ),
    ];
    let request = |index: usize, subject: &str, signed: bool| {
        let (uri, body, _) = &submissions[index];
        wire_request(
            Method::POST,
            uri.clone(),
            subject,
            serde_json::to_vec(body).unwrap(),
            signed.then_some((sender, &token)),
        )
    };
    let full = receiver.relay.hold_observation_fixture_slots();
    for index in 0..submissions.len() {
        let accepted = assert_before_slots(
            &f,
            receiver,
            request(index, "shared-admin", true),
            StatusCode::TOO_MANY_REQUESTS,
            1,
        )
        .await;
        assert_eq!(accepted.headers()["retry-after"], "1");
    }
    drop(full);

    let pending: Vec<_> = (0..submissions.len())
        .map(|index| request(index, "shared-admin", true))
        .collect();
    let current = f.store.resource_access_snapshot(&target).await.unwrap();
    let mut downgrade =
        super::super::super::super::mutation(&current, "observation-downgrade", ShareMode::View);
    downgrade.change = layer2_core::resource_access::ShareChange::SetMode {
        share_id: share.share.id,
        mode: ShareMode::View,
    };
    downgrade.expected_share_revision = Some(share.share.revision);
    f.store.mutate_share(downgrade).await.unwrap();

    for (index, pending) in pending.into_iter().enumerate() {
        assert_submission_denied(&f, receiver, pending, submissions[index].2).await;
    }
    for saturated in [false, true] {
        let _full = saturated.then(|| receiver.relay.hold_observation_fixture_slots());
        for (index, (_, _, code)) in submissions.iter().enumerate() {
            for subject in ["shared-reader", "shared-admin"] {
                for signed in [false, true] {
                    assert_submission_denied(&f, receiver, request(index, subject, signed), *code)
                        .await;
                }
            }
        }
    }
    assert_eq!(
        f.store
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap(),
        retained_commands,
        "the relay refusals must not add to the seeded command receipts"
    );
    drop(replicas);
    f.close().await;
}

async fn assert_submission_denied(
    f: &Fixture,
    receiver: &Server,
    request: Request,
    code: Option<&str>,
) {
    let refused = assert_before_slots(f, receiver, request, StatusCode::FORBIDDEN, 0).await;
    let body = to_bytes(refused.into_body(), 4096).await.unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&body).unwrap();
    if let Some(code) = code {
        assert_eq!(problem["error"]["code"], code);
    } else {
        assert_eq!(problem["code"], "resource_forbidden");
    }
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_receiver_rejects_invalid_members_and_destinations_before_capacity() {
    let mut f = Fixture::semantic(100).await;
    agents(&mut f, false, false).await;
    let (replicas, owner, token) = replicas(&f).await;
    let receiver = &replicas[owner];
    let sender = &replicas[1 - owner];
    let uri: Uri = format!("/api/v1/agui/events?thread_id={}&follow=false", f.agent.id)
        .parse()
        .unwrap();
    let request = |token: &OwnershipToken| {
        wire_request(
            Method::GET,
            uri.clone(),
            f.agent.owner.as_str(),
            Vec::new(),
            Some((sender, token)),
        )
    };
    let wrong_agent = OwnershipToken {
        agent_id: AgentId("agt_fixture_wrong".into()),
        ..token.clone()
    };
    let wrong_recipient = OwnershipToken {
        instance_id: sender.coordinator.instance_id.clone(),
        ..token.clone()
    };
    let stale_epoch = OwnershipToken {
        epoch: token.epoch + 1,
        ..token.clone()
    };
    for saturated in [false, true] {
        let _full = saturated.then(|| receiver.relay.hold_observation_fixture_slots());
        for (invalid, lookups) in [(&wrong_agent, 0), (&wrong_recipient, 0), (&stale_epoch, 1)] {
            assert_before_slots(
                &f,
                receiver,
                request(invalid),
                StatusCode::SERVICE_UNAVAILABLE,
                lookups,
            )
            .await;
        }
        if saturated {
            let response = assert_before_slots(
                &f,
                receiver,
                request(&token),
                StatusCode::TOO_MANY_REQUESTS,
                1,
            )
            .await;
            assert_eq!(response.headers()["retry-after"], "1");
            let body = to_bytes(response.into_body(), 4096).await.unwrap();
            assert_eq!(
                serde_json::from_slice::<serde_json::Value>(&body).unwrap()["code"],
                "relay_observer_capacity_exhausted"
            );
        }
    }
    let pending = [request(&token), request(&token)];
    sender.coordinator.begin_drain().await;
    for (saturated, request) in [false, true].into_iter().zip(pending) {
        let _full = saturated.then(|| receiver.relay.hold_observation_fixture_slots());
        assert_before_slots(&f, receiver, request, StatusCode::FORBIDDEN, 0).await;
    }
    drop(replicas);
    f.close().await;
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn audited_observer_gets_remain_bodyless_under_ordinary_byte_pressure() {
    let mut f = Fixture::semantic(100).await;
    agents(&mut f, false, false).await;
    let (replicas, owner, token) = replicas(&f).await;
    let receiver = &replicas[owner];
    let sender = &replicas[1 - owner];
    let pressure = receiver.relay.hold_fixture_ordinary_body_budget();
    let path = format!("/api/v1/agui/events?thread_id={}&follow=false", f.agent.id);
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    for replica in [receiver, sender] {
        let response = client
            .get(format!("{}{}", replica.address, path))
            .bearer_auth(format!("observer:{}", f.agent.owner))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        response.bytes().await.unwrap();
        available(&replicas, &[1, 1]).await;
    }
    for peer in [None, Some((sender, &token))] {
        let request = wire_request(
            Method::GET,
            path.parse().unwrap(),
            f.agent.owner.as_str(),
            b"unexpected body".to_vec(),
            peer,
        );
        assert_before_slots(&f, receiver, request, StatusCode::PAYLOAD_TOO_LARGE, 0).await;
    }
    drop(pressure);
    drop(replicas);
    f.close().await;
}
