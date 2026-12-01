use super::*;
use layer2_core::sandbox::{AgentLiveError, AgentUpdateRecorder};

#[test]
fn relay_routes_use_their_admission_class() {
    use axum::http::Method;
    for (path, method, expected) in [
        (
            "/internal/agent-manager/v1/live/agt_one",
            Method::GET,
            capacity::Class::Observer,
        ),
        (
            "/internal/agent-manager/v1/control/agt_one",
            Method::POST,
            capacity::Class::Control,
        ),
        (
            "/api/v1/agents/agt_one/recover-worktree",
            Method::POST,
            capacity::Class::Control,
        ),
        (
            "/api/v1/agents/agt_one/skills",
            Method::POST,
            capacity::Class::Control,
        ),
        (
            "/api/v1/agents/agt_one/skills",
            Method::GET,
            capacity::Class::Ordinary,
        ),
        (
            "/api/v1/agents/agt_one/files",
            Method::POST,
            capacity::Class::Ordinary,
        ),
        (
            "/api/v1/agents/agt_one/browser/control",
            Method::POST,
            capacity::Class::Ordinary,
        ),
    ] {
        assert_eq!(capacity::class(path, &method), expected);
    }
}

#[tokio::test]
async fn owner_call_capacity_stays_typed_and_recoverable_across_http() {
    use axum::{routing::get, Router};
    use layer3_adapter::{agent_sandbox::*, AdapterError};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/capacity",
        get(|| async {
            call_failure::response(
                RuntimeCapacityFailure {
                    kind: RuntimePermitKind::Stream,
                    class: RuntimeWorkloadClass::Continuity,
                    reason: RuntimeCapacityReason::Exhausted,
                }
                .into(),
            )
        }),
    );
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let response = reqwest::Client::new()
        .get(format!("http://{address}/capacity"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 429);
    assert_eq!(response.headers()["retry-after"], "1");
    let error = call_failure::CallFailure::remote(response, RuntimeWorkloadClass::Continuity)
        .await
        .into_adapter("lost");
    assert!(matches!(
        error,
        AdapterError::RuntimeCapacity(RuntimeCapacityFailure {
            kind: RuntimePermitKind::Stream,
            class: RuntimeWorkloadClass::Continuity,
            ..
        })
    ));
    for class in [
        RuntimeWorkloadClass::Continuity,
        RuntimeWorkloadClass::Control,
    ] {
        let error = call_failure::CallFailure::problem("relay_capacity_exhausted", class)
            .into_adapter("lost");
        assert!(
            matches!(error, AdapterError::Unavailable(ref detail) if detail == "relay_capacity_exhausted: slots_exhausted")
        );
        let unknown =
            call_failure::CallFailure::problem("unknown", class).into_adapter("owner unavailable");
        assert!(
            matches!(unknown, AdapterError::Unavailable(ref detail) if detail == "owner unavailable")
        );
    }
    server.abort();
}

#[tokio::test]
async fn all_384_observers_can_coexist_with_84_controls() {
    let (store, instances) = cluster_with_capacity(
        1,
        crate::config::RelayCapacityConfig {
            ordinary_limit: 2,
            ..Default::default()
        },
    )
    .await;
    let id = AgentId("agt-quota-observers".into());
    let (owner, authority) = acquire(&store, &instances, &id).await;
    let instance = &instances[owner];
    let mut observers = Vec::new();
    for _ in 0..300 {
        observers.push(instance.updates.admit_live(&id).await.unwrap().unwrap());
    }
    assert_eq!(instance.relay.available_slots(capacity::Class::Control), 84);
    authority
        .run(async {
            instance
                .updates
                .publish_live_fixture(fragment(&id, "shared"));
        })
        .await
        .unwrap();
    for observer in &mut observers {
        assert_eq!(observer.recv().await.unwrap().delta, "shared");
    }
    for _ in 300..384 {
        observers.push(instance.updates.admit_live(&id).await.unwrap().unwrap());
    }
    assert!(matches!(
        instance.updates.admit_live(&id).await,
        Err(AgentLiveError::Capacity)
    ));
    let ordinary: Vec<_> = (0..2)
        .map(|_| instance.relay.acquire(capacity::Class::Ordinary).unwrap())
        .collect();
    let body_pressure = instance
        .relay
        .body_budget
        .clone()
        .try_acquire_many_owned(MAX_BUFFERED_BODY_BYTES as u32)
        .unwrap();
    let api = client();
    let request = || {
        api.post(format!("{}/api/v1/agents/{id}/stop", instance.address))
            .bearer_auth("synthetic-authorized")
    };
    let mut controls = Vec::new();
    for _ in 0..84 {
        let mut response = request().send().await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.chunk().await.unwrap().unwrap().as_ref(),
            b"control entered"
        );
        controls.push(response);
    }
    assert_eq!(instance.relay.available_slots(capacity::Class::Control), 0);
    assert_eq!(instance.relay.available_slots(capacity::Class::Observer), 0);
    assert_eq!(instance.relay.available_slots(capacity::Class::Ordinary), 0);
    let refused = request().send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.headers()["retry-after"], "1");
    authority
        .run(async {
            instance
                .updates
                .publish_live_fixture(fragment(&id, "accepted-output-at-capacity"));
        })
        .await
        .unwrap();
    for observer in &mut observers {
        assert_eq!(
            observer.recv().await.unwrap().delta,
            "accepted-output-at-capacity"
        );
    }
    drop(controls);
    tokio::time::timeout(Duration::from_secs(2), async {
        while instance.relay.available_slots(capacity::Class::Control) != 84 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(instance.relay.available_test_slots(), 0);
    assert_eq!(instance.relay.available_test_ordinary_slots(), 0);
    drop((ordinary, body_pressure));
    drop(observers);
    tokio::time::timeout(Duration::from_secs(2), async {
        while instance.relay.available_test_slots() != 384 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn remote_saturation_is_typed_before_subscription_admission_and_recovers() {
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer({
            let log = log.clone();
            move || AdmissionLog(log.clone())
        })
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let (store, instances) = cluster(2).await;
    let id = AgentId("agt-remote-quota".into());
    let (owner, _authority) = acquire(&store, &instances, &id).await;
    let peer = &instances[1 - owner];
    let full: Vec<_> = (0..MAX_STREAMS)
        .map(|_| {
            instances[owner]
                .relay
                .acquire(capacity::Class::Observer)
                .unwrap()
        })
        .collect();
    assert!(matches!(
        peer.updates.admit_live(&id).await,
        Err(AgentLiveError::Capacity)
    ));
    {
        let text = log.lock().unwrap();
        let text = std::str::from_utf8(&text).unwrap();
        let entries: Vec<_> = text
            .lines()
            .filter(|line| line.contains("INFO cma::agent_manager::peer_live_admission:"))
            .collect();
        assert_eq!(entries.len(), 2, "{entries:?}");
        for (entry, side, reason) in [
            (entries[0], "owner", "observer_slots_exhausted"),
            (entries[1], "follower", "peer_response"),
        ] {
            assert!(entry.contains(&format!(
                "side=\"{side}\" http_status=429 reason=\"{reason}\""
            )));
            assert!(!entry.contains(id.as_str()));
            assert!(!entry.contains(&instances[owner].address));
        }
        let request_hash = |entry: &str| {
            entry
                .split_whitespace()
                .find_map(|field| field.strip_prefix("request_sha256="))
                .unwrap()
                .to_owned()
        };
        let hash = request_hash(entries[0]);
        assert_eq!(hash.len(), 64);
        assert!(hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(hash, request_hash(entries[1]));
    }
    drop(full);
    let admitted = peer.updates.admit_live(&id).await.unwrap().unwrap();
    assert_eq!(
        instances[owner].relay.available_test_slots(),
        MAX_STREAMS - 1,
        "owner body has exactly one slot"
    );
    drop(admitted);
    tokio::time::timeout(Duration::from_secs(2), async {
        while peer.relay.available_test_slots() != MAX_STREAMS {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn signed_live_owner_token_mismatch_is_redacted_and_reports_the_check() {
    use axum::http::{HeaderMap, Method, Uri};

    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let subscriber = tracing_subscriber::fmt()
        .without_time()
        .with_ansi(false)
        .with_writer({
            let log = log.clone();
            move || AdmissionLog(log.clone())
        })
        .finish();
    let _subscriber = tracing::subscriber::set_default(subscriber);
    let (store, instances) = cluster(2).await;
    let id = AgentId("agt-stale-observation".into());
    let (owner, authority) = acquire(&store, &instances, &id).await;
    let peer = &instances[1 - owner];
    let mut token = authority.token.clone();
    token.epoch += 1;
    let uri: Uri = format!("{PREFIX}/live/{id}?live_control=1")
        .parse()
        .unwrap();
    let headers = peer
        .relay
        .authentication
        .signed_headers(
            &peer.coordinator.instance_id,
            &token,
            &Method::GET,
            &uri,
            HeaderMap::new(),
            &[],
        )
        .unwrap();

    let response = reqwest::Client::new()
        .get(format!("{}{uri}", instances[owner].address))
        .headers(headers)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 503);
    let text = log.lock().unwrap();
    let text = std::str::from_utf8(&text).unwrap();
    let refusal = text
        .lines()
        .find(|line| line.contains("INFO cma::agent_manager::peer_live_admission:"))
        .unwrap();
    assert!(refusal.contains(
        "side=\"owner\" http_status=503 reason=\"authority_changed\" authority_check=\"signed_owner_token\""
    ));
    assert!(!refusal.contains(id.as_str()));
    assert!(!refusal.contains(&instances[owner].address));
}

struct AdmissionLog(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for AdmissionLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn relay_capacity_responses_are_named_retryable_and_body_free() {
    use axum::body::to_bytes;
    for (observer, code) in [
        (true, "relay_observer_capacity_exhausted"),
        (false, "relay_capacity_exhausted"),
    ] {
        let response = capacity::refused(observer);
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()["retry-after"], "1");
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(body["code"], code);
        assert!(body.get("occupancy").is_none());
    }
}

#[tokio::test]
async fn observer_survives_initial_owner_election_and_resumes_live_delivery() {
    let (store, instances) = cluster(1).await;
    let id = AgentId("agt-owner-not-yet-elected".into());
    let mut subscription = instances[0].updates.admit_live(&id).await.unwrap().unwrap();
    let (owner, authority) = acquire(&store, &instances, &id).await;
    subscribed(&instances[owner], &id, 1).await;
    authority
        .run(async {
            instances[owner]
                .updates
                .publish_live_fixture(fragment(&id, "after-election"));
        })
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), subscription.recv())
            .await
            .unwrap()
            .unwrap()
            .delta,
        "after-election"
    );
}

#[tokio::test]
async fn expired_read_custody_cannot_spend_a_second_slot_or_fall_back_to_native_ownership() {
    use layer2_core::sandbox::agent_observation::*;
    let (_, instances) = cluster_with_capacity(
        1,
        crate::config::RelayCapacityConfig {
            observer_limit: 2,
            ..Default::default()
        },
    )
    .await;
    let instance = &instances[0];
    let id = AgentId("agt-read-custody-expired".into());
    let _permit = instance.relay.acquire(capacity::Class::Observer).unwrap();
    let authority = AgentObservationAuthority::new(
        AgentObservationToken {
            agent_id: id.clone(),
            created_at: "fixture".into(),
            instance_id: instance.coordinator.instance_id.clone(),
            epoch: 1,
        },
        tokio::time::Instant::now(),
    );
    let result = admitted_observation(
        id.clone(),
        observation_scope(authority, instance.updates.admit_live(&id)),
    )
    .await;
    assert!(matches!(result, Err(AgentLiveError::Unavailable)));
    assert_eq!(instance.relay.available_test_slots(), 1);
    assert!(instance
        .coordinator
        .store
        .owner(&id)
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn queued_cancel_reaches_the_owner_with_both_ordinary_pools_full() {
    let config = crate::config::RelayCapacityConfig {
        ordinary_limit: 1,
        control_limit: 1,
        ..Default::default()
    };
    let (store, instances) = cluster_with_capacity(2, config).await;
    let id = AgentId("agt-cancel-isolated".into());
    let (owner, _authority) = acquire(&store, &instances, &id).await;
    let _pressure: Vec<_> = instances
        .iter()
        .map(|instance| {
            (
                instance.relay.acquire(capacity::Class::Ordinary).unwrap(),
                instance
                    .relay
                    .body_budget
                    .clone()
                    .try_acquire_many_owned(MAX_BUFFERED_BODY_BYTES as u32)
                    .unwrap(),
            )
        })
        .collect();
    let peer = &instances[1 - owner];
    let api = client();
    let request = || {
        api.post(format!(
            "{}/api/v2/agents/{id}/responses/resp_fixture/queued-cancellation",
            peer.address
        ))
        .bearer_auth("synthetic-authorized")
        .body("{}")
    };
    let mut response = request().send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.chunk().await.unwrap().unwrap().as_ref(),
        b"control entered"
    );
    assert!(instances
        .iter()
        .all(|instance| instance.relay.available_slots(capacity::Class::Control) == 0));
    assert_eq!(
        request().send().await.unwrap().status(),
        StatusCode::TOO_MANY_REQUESTS
    );
    drop(response);
    tokio::time::timeout(Duration::from_secs(2), async {
        while instances
            .iter()
            .any(|instance| instance.relay.available_slots(capacity::Class::Control) != 1)
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(instances
        .iter()
        .all(|instance| instance.relay.available_test_ordinary_slots() == 0));
}
