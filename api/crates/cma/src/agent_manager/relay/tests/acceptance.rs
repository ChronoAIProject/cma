//! HTTP relay acceptance with independently observed source and receiver policy.
//! The store and caller are synthetic; these timings measure the local relay only.
use super::*;
use axum::{body::Bytes, extract::State, Extension};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct Probe {
    allowed: AtomicBool,
    authorizations: AtomicUsize,
    effects: AtomicUsize,
}

#[async_trait::async_trait]
impl public_access::PublicAuthorization for Probe {
    async fn authorize(
        &self,
        request: public_access::PublicRequest<'_>,
    ) -> Result<
        Option<layer2_core::sandbox::agent_filesystem::FileWriteTarget>,
        public_access::PublicRefusal,
    > {
        self.authorizations.fetch_add(1, Ordering::SeqCst);
        if self.allowed.load(Ordering::SeqCst)
            && request.context.caller.subject.as_str() == "synthetic-caller"
            && request
                .headers
                .get("authorization")
                .is_some_and(|value| value == "Bearer synthetic-authorized")
        {
            Ok(None)
        } else {
            Err(StatusCode::FORBIDDEN.into())
        }
    }
}

async fn accept(
    State(probe): State<Arc<Probe>>,
    peer: Option<Extension<http::VerifiedPeer>>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    let owner = layer2_core::agent_ownership::execution_owner()
        .expect("acceptance must run under current ownership");
    probe.effects.fetch_add(1, Ordering::SeqCst);
    (
        StatusCode::ACCEPTED,
        axum::Json(json!({
            "status": "accepted",
            "owner": owner.instance_id,
            "epoch": owner.epoch,
            "relayed": peer.is_some(),
            "uri": uri.to_string(),
            "body": body.to_vec(),
            "request": headers.get("x-request-id").unwrap().to_str().unwrap(),
            "idempotency": headers.get("idempotency-key").unwrap().to_str().unwrap(),
        })),
    )
}

async fn replicas() -> (Arc<MemoryOwnershipStore>, Vec<Instance>, Vec<Arc<Probe>>) {
    let store = Arc::new(MemoryOwnershipStore::default());
    let mut instances = Vec::new();
    let mut probes = Vec::new();
    for index in 0..2 {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let coordinator = OwnershipCoordinator::register(
            store.client(),
            Member {
                instance_id: format!("acceptance-{index}"),
                protocol: PROTOCOL_VERSION,
                relay_address: address.clone(),
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: 16,
            },
        )
        .await
        .unwrap();
        let updates = DurableAgentUpdateRecorder::new(Arc::new(InMemorySandboxStore::default()));
        let relay = Relay::new(
            coordinator.clone(),
            &updates,
            ring::hmac::Key::new(ring::hmac::HMAC_SHA256, b"acceptance-fixture-key"),
        )
        .unwrap();
        let probe = Arc::new(Probe {
            allowed: AtomicBool::new(true),
            authorizations: AtomicUsize::new(0),
            effects: AtomicUsize::new(0),
        });
        assert!(relay.public_access.set(probe.clone()).is_ok());
        let router = relay
            .routes(
                Router::new()
                    .route("/api/v1/agents/{agent}/files", axum::routing::post(accept))
                    .with_state(probe.clone()),
            )
            .layer(axum::middleware::from_fn(test_auth));
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        instances.push(Instance {
            coordinator,
            relay,
            updates,
            address,
            server,
        });
        probes.push(probe);
    }
    (store, instances, probes)
}

/// Canonical, so the request context preserves it across the relay.
const ACCEPTANCE_REQUEST: &str = "00000000-0000-4000-8000-0000000000a1";

fn headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in [
        ("authorization", "Bearer synthetic-authorized"),
        ("content-type", "application/json"),
        ("x-request-id", ACCEPTANCE_REQUEST),
        ("idempotency-key", "acceptance-operation"),
    ] {
        headers.insert(name, value.parse().unwrap());
    }
    headers
}

#[tokio::test]
async fn non_owner_acceptance_preserves_authorization_body_and_request_identity() {
    let (store, instances, probes) = replicas().await;
    let id = AgentId("agt-acceptance".into());
    let (owner, authority) = acquire(&store, &instances, &id).await;
    let peer = 1 - owner;
    let client = client();
    let path = format!("/api/v1/agents/{id}/files?path=fixture.txt");
    let body = b"{\"content\":\"synthetic\"}";
    let mut direct = Vec::new();
    let mut relayed = Vec::new();
    // Alternate order to avoid assigning all connection warmup to one path.
    // Preserve every measured sample; this is not a production latency gate.
    for round in 0..40 {
        let order = if round % 2 == 0 {
            [peer, owner]
        } else {
            [owner, peer]
        };
        for ingress in order {
            let start = std::time::Instant::now();
            let response = client
                .post(format!("{}{path}", instances[ingress].address))
                .headers(headers())
                .body(body.to_vec())
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::ACCEPTED);
            let accepted: Value = response.json().await.unwrap();
            let elapsed_us = start.elapsed().as_micros();
            assert_eq!(accepted["status"], "accepted");
            assert_eq!(accepted["owner"], instances[owner].coordinator.instance_id);
            assert_eq!(accepted["epoch"], authority.token.epoch);
            assert_eq!(accepted["relayed"], ingress == peer);
            assert_eq!(accepted["uri"], path);
            assert_eq!(accepted["body"], json!(body.to_vec()));
            assert_eq!(accepted["request"], ACCEPTANCE_REQUEST);
            assert_eq!(accepted["idempotency"], "acceptance-operation");
            if ingress == peer {
                relayed.push(elapsed_us);
            } else {
                direct.push(elapsed_us);
            }
        }
    }
    assert_eq!(probes[peer].authorizations.load(Ordering::SeqCst), 40);
    assert_eq!(probes[owner].authorizations.load(Ordering::SeqCst), 80);
    assert_eq!(probes[peer].effects.load(Ordering::SeqCst), 0);
    assert_eq!(probes[owner].effects.load(Ordering::SeqCst), 80);
    println!(
        "relay_acceptance_latency {}",
        json!({
            "unit": "microseconds", "samples_per_path": 40,
            "direct": direct, "relayed": relayed, "failed": 0,
            "scope": "loopback_http_synthetic_policy_and_memory_ownership",
        })
    );
}

#[tokio::test]
async fn receiver_denial_and_missing_caller_never_reach_acceptance() {
    let (store, instances, probes) = replicas().await;
    let id = AgentId("agt-acceptance-denied".into());
    let (owner, _) = acquire(&store, &instances, &id).await;
    let peer = 1 - owner;
    let url = format!("{}/api/v1/agents/{id}/files", instances[peer].address);
    let client = client();
    assert_eq!(
        client.post(&url).send().await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(probes[peer].authorizations.load(Ordering::SeqCst), 0);
    assert_eq!(probes[owner].authorizations.load(Ordering::SeqCst), 0);
    probes[owner].allowed.store(false, Ordering::SeqCst);
    assert_eq!(
        client
            .post(url)
            .headers(headers())
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(probes[peer].authorizations.load(Ordering::SeqCst), 1);
    assert_eq!(probes[owner].authorizations.load(Ordering::SeqCst), 1);
    assert!(probes
        .iter()
        .all(|probe| probe.effects.load(Ordering::SeqCst) == 0));
}

#[tokio::test]
async fn receiver_rejects_tampered_and_replayed_peer_proofs() {
    let (store, instances, probes) = replicas().await;
    let id = AgentId("agt-acceptance-proof".into());
    let (owner, authority) = acquire(&store, &instances, &id).await;
    let peer = 1 - owner;
    let uri: Uri = format!("/api/v1/agents/{id}/files").parse().unwrap();
    let body = b"{\"content\":\"synthetic\"}";
    let proof = instances[peer]
        .relay
        .authentication
        .sign(
            &instances[peer].coordinator.instance_id,
            &authority.token,
            &Method::POST,
            &uri,
            &headers(),
            body,
        )
        .unwrap();
    let client = client();
    let url = format!("{}{uri}", instances[owner].address);
    for (sent, expected) in [
        (b"changed".as_slice(), StatusCode::FORBIDDEN),
        (body.as_slice(), StatusCode::ACCEPTED),
        (body.as_slice(), StatusCode::FORBIDDEN),
    ] {
        let response = client
            .post(&url)
            .headers(headers())
            .header(PROOF, &proof)
            .body(sent.to_vec())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
        response.bytes().await.unwrap();
    }
    assert_eq!(probes[owner].effects.load(Ordering::SeqCst), 1);
    assert_eq!(probes[peer].effects.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn audited_reads_reserve_exactly_the_body_once_on_each_hop() {
    let (store, instances) = cluster_fixture::audited_cluster(2, Default::default()).await;
    let id = AgentId("agt-file-read-pressure".into());
    let (owner, _authority) = acquire(&store, &instances, &id).await;
    let peer = &instances[1 - owner];
    let url = format!(
        "{}/api/v1/agents/{id}/files/content?path=a&max_bytes=1",
        peer.address
    );
    let api = client();
    let read = || api.get(&url).bearer_auth("synthetic-authorized");
    let pressure: Vec<_> = instances
        .iter()
        .map(|instance| {
            instance
                .relay
                .body_budget
                .clone()
                .try_acquire_many_owned((MAX_BUFFERED_BODY_BYTES - 2) as u32)
                .unwrap()
        })
        .collect();
    let response = read().body("{}").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let reply = response.json::<Value>().await.unwrap();
    assert_eq!(reply["bytes"], 2);
    assert_eq!(reply["instance"], instances[owner].coordinator.instance_id);
    let refused = read().body("abc").send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    let replies = futures_util::future::join_all((0..2).map(|_| read().send())).await;
    for response in replies {
        let response = response.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.json::<Value>().await.unwrap()["bytes"], 0);
    }
    drop(pressure);
    for instance in &instances {
        assert_eq!(
            instance.relay.body_budget.available_permits(),
            MAX_BUFFERED_BODY_BYTES
        );
    }
}

#[tokio::test]
async fn audited_cancel_handoff_preserves_ordinary_and_control_capacity() {
    let config = crate::config::RelayCapacityConfig {
        ordinary_limit: 1,
        control_limit: 1,
        ..Default::default()
    };
    let (store, instances) = cluster_fixture::audited_cluster(2, config).await;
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
    // Both hops have room for precisely this request. The signed receiver
    // must reuse the verified reservation, not charge the same body twice.
    let pressure: Vec<_> = instances
        .iter()
        .map(|instance| {
            instance
                .relay
                .control_body_budget
                .clone()
                .try_acquire_many_owned((MAX_BUFFERED_BODY_BYTES - 2) as u32)
                .unwrap()
        })
        .collect();
    // A short burst at the authenticated source should wait without occupying
    // the owner or buffering another copy of the cancellation body.
    let occupied = peer.relay.acquire(capacity::Class::Control).unwrap();
    let release = async {
        while peer.relay.available_control_waiters() != 0 {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            instances[owner]
                .relay
                .available_slots(capacity::Class::Control),
            1
        );
        assert_eq!(peer.relay.control_body_budget.available_permits(), 0);
        drop(occupied);
    };
    let (response, ()) = tokio::time::timeout(Duration::from_secs(2), async {
        tokio::join!(request().send(), release)
    })
    .await
    .unwrap();
    let mut response = response.unwrap();
    assert_eq!(peer.relay.available_control_waiters(), 1);
    drop(pressure);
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

    let source_body = peer
        .relay
        .control_body_budget
        .clone()
        .try_acquire_many_owned(MAX_BUFFERED_BODY_BYTES as u32)
        .unwrap();
    let refused = request().send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.headers()["retry-after"], "1");
    assert_eq!(
        refused.json::<Value>().await.unwrap()["code"],
        "relay_capacity_exhausted"
    );
    let local = api
        .post(format!(
            "{}/api/v2/agents/{id}/responses/resp_unclaimed/queued-cancellation",
            peer.address
        ))
        .bearer_auth("synthetic-authorized")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(local.status(), StatusCode::NO_CONTENT);
    drop(source_body);
    let receiver_body = instances[owner]
        .relay
        .control_body_budget
        .clone()
        .try_acquire_many_owned(MAX_BUFFERED_BODY_BYTES as u32)
        .unwrap();
    let refused = request().send().await.unwrap();
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(refused.headers()["retry-after"], "1");
    assert_eq!(
        refused.json::<Value>().await.unwrap()["code"],
        "relay_capacity_exhausted"
    );
    drop(receiver_body);
    assert_eq!(request().send().await.unwrap().status(), StatusCode::OK);
}
