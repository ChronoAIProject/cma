use super::*;
use layer3_adapter::RuntimeOutputSource;

#[path = "response_shared_submission.rs"]
mod submission;
use submission::*;

#[path = "response_shared_proof_tests.rs"]
mod proof;
use sha2::{Digest, Sha256};
use std::{
    io::{self, Write},
    sync::{atomic::Ordering, Mutex},
};

#[derive(Clone, Default)]
struct Output(Arc<Mutex<Vec<u8>>>);

impl Write for Output {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Output {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

impl Output {
    fn events(&self) -> Vec<Value> {
        let bytes = self.0.lock().unwrap();
        std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap()["fields"].clone())
            .collect()
    }
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn response_open_trace_joins_concurrent_attempts_without_changing_wire_results() {
    let output = Output::default();
    let dispatch = tracing::Dispatch::new(
        tracing_subscriber::fmt()
            .with_env_filter("cma::agent_manager::observation_open=debug")
            .with_writer(output.clone())
            .json()
            .finish(),
    );
    let (f, id) = retained(100).await;
    let replicas = traced_servers(&f, dispatch).await;
    let client = client();
    let path = format!("/api/v2/responses/{id}/events");
    let destination = replicas[0]
        .observation
        .destination(&f.agent.id, &f.agent.created_at)
        .await
        .unwrap();
    let owner = replicas
        .iter()
        .position(|replica| replica.address == destination.member.relay_address)
        .unwrap();
    let peer = 1 - owner;
    let expected_epoch = destination.authority.token.epoch;
    let expected_owner = &destination.authority.token.instance_id;
    let open = |index: usize, attempt: uuid::Uuid| {
        request(&client, &f, &replicas[index], &path)
            .header("x-request-id", attempt.to_string())
            .send()
    };

    let default_off = open(peer, uuid::Uuid::new_v4()).await.unwrap();
    assert_eq!(default_off.status(), reqwest::StatusCode::OK);
    drop(default_off);
    assert!(output.events().is_empty());

    for replica in &replicas {
        replica.relay.enable_observation_open_trace();
    }
    let success_id = uuid::Uuid::new_v4();
    let success = open(peer, success_id).await.unwrap();
    assert_eq!(success.status(), reqwest::StatusCode::OK);
    assert_eq!(success.headers()["content-type"], "text/event-stream");
    drop(success);

    replicas[owner].stall.store(true, Ordering::SeqCst);
    let concurrent = [
        uuid::Uuid::new_v4(),
        uuid::Uuid::parse_str("00112233-4455-1677-8899-aabbccddeeff").unwrap(),
    ];
    let (left, right) = tokio::join!(open(peer, concurrent[0]), open(peer, concurrent[1]));
    for response in [left.unwrap(), right.unwrap()] {
        assert_unavailable(response).await;
    }
    replicas[owner].stall.store(false, Ordering::SeqCst);
    replicas[peer].coordinator.begin_drain().await;
    let unknown_id = uuid::Uuid::new_v4();
    assert_unavailable(open(peer, unknown_id).await.unwrap()).await;
    let snapshot = request(
        &client,
        &f,
        &replicas[peer],
        &format!("/api/v2/responses/{id}"),
    )
    .header("x-request-id", uuid::Uuid::new_v4().to_string())
    .send()
    .await
    .unwrap();
    assert_unavailable(snapshot).await;

    let recorded = output.events();
    assert_eq!(recorded.len(), 4);
    let events_for = |id: uuid::Uuid| {
        let hash = format!("{:x}", Sha256::digest(id.to_string()));
        recorded
            .iter()
            .filter(|row| row["request_sha256"] == hash)
            .collect::<Vec<_>>()
    };
    let success = events_for(success_id);
    assert_eq!(success.len(), 1);
    assert_eq!(success[0]["branch"], "sse_opened");
    assert_eq!(success[0]["hop"], "ingress");
    assert_eq!(success[0]["read_epoch"].as_u64(), Some(expected_epoch));

    for id in concurrent {
        let rows = events_for(id);
        assert_eq!(rows.len(), 1);
        let row = rows[0];
        assert_eq!(row["branch"], "peer_admission_deadline");
        assert_eq!(row["hop"], "ingress");
        assert_eq!(row["http_status"], 503);
        assert_eq!(row["read_epoch"].as_u64(), Some(expected_epoch));
        assert_eq!(row["read_owner"], expected_owner.as_str());
        assert!(row["source_file"]
            .as_str()
            .unwrap()
            .ends_with("/observation.rs"));
        assert!(row["source_line"].as_u64().unwrap() > 0);
    }

    let rows = events_for(unknown_id);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["branch"], "coordinator_not_ready");
    assert!(rows[0]["read_epoch"].is_null());
    assert!(rows[0]["read_owner"].is_null());
    assert!(rows[0]["signed_epoch"].is_null());
    assert!(!String::from_utf8(output.0.lock().unwrap().clone())
        .unwrap()
        .contains(id.as_str()));

    drop(replicas);
    f.close().await;
}

async fn assert_unavailable(response: reqwest::Response) {
    assert_eq!(response.status(), reqwest::StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        response.headers()["content-type"],
        "application/problem+json"
    );
    assert_eq!(
        response.json::<Value>().await.unwrap()["code"],
        "agent_owner_unavailable"
    );
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn response_submit_trace_links_both_post_routes_without_logging_request_content() {
    let output = Output::default();
    let dispatch = tracing::Dispatch::new(
        tracing_subscriber::fmt()
            .with_env_filter("cma::agent_manager::observation_open=debug")
            .with_writer(output.clone())
            .json()
            .finish(),
    );
    let (f, worker, sends) = submission_fixture().await;
    let replicas = traced_servers(&f, dispatch).await;
    let client = client();
    let token = replicas[0]
        .observation
        .destination(&f.agent.id, &f.agent.created_at)
        .await
        .unwrap()
        .authority
        .token
        .clone();
    let peer = replicas
        .iter()
        .find(|replica| replica.coordinator.instance_id != token.instance_id)
        .unwrap();
    let owner = replicas
        .iter()
        .find(|replica| replica.coordinator.instance_id == token.instance_id)
        .unwrap();
    let paths = [
        format!("/api/v2/agents/{}/responses", f.agent.id),
        "/api/v2/responses".into(),
    ];
    let post = |path: &str, request_id: uuid::Uuid, key: uuid::Uuid| {
        client
            .post(format!("{}{path}", peer.address))
            .bearer_auth(format!("observer:{}", f.agent.owner))
            .header("x-request-id", request_id.to_string())
            .header("idempotency-key", key.to_string())
            .json(&serde_json::json!({
                "conversation": {"id": f.agent.id.as_str()},
                "input": "synthetic trace body",
                "stream": true
            }))
            .send()
    };
    let receipt_path = format!("/api/v2/agents/{}/responses/receipt", f.agent.id);
    let response = post(&paths[0], uuid::Uuid::new_v4(), uuid::Uuid::new_v4())
        .await
        .unwrap();
    let response = assert_submit_ok(response).await;
    assert!(output.events().is_empty());
    let first_id = response.headers()["x-cma-command-id"]
        .to_str()
        .unwrap()
        .to_owned();
    let first_response_id = response.headers()["x-cma-response-id"]
        .to_str()
        .unwrap()
        .to_owned();
    let mut runtime_output = RuntimeOutputSource {
        stream_id: uuid::Uuid::new_v4().to_string(),
        native_conversation_id: f.agent.conversation.conversation_id.clone().unwrap(),
        cursor: 1,
        payload_sha256: "a".repeat(64),
    };
    complete_turn(
        &f,
        owner,
        &worker,
        &first_id,
        &first_response_id,
        response,
        &mut runtime_output,
    )
    .await;
    assert_eq!(sends.load(Ordering::SeqCst), 1);

    for replica in &replicas {
        replica.relay.enable_observation_open_trace();
    }
    for path in paths {
        let prior = f
            .store
            .agent_commands
            .count_documents(doc! {})
            .await
            .unwrap();
        let request_id = uuid::Uuid::new_v4();
        let key = uuid::Uuid::new_v4();
        owner.stall.store(true, Ordering::SeqCst);
        assert_unavailable(post(&path, uuid::Uuid::new_v4(), key).await.unwrap()).await;
        owner.stall.store(false, Ordering::SeqCst);
        let receipt = post(&receipt_path, uuid::Uuid::new_v4(), key)
            .await
            .unwrap();
        assert_eq!(receipt.status(), reqwest::StatusCode::OK);
        assert!(receipt.json::<Value>().await.unwrap().is_null());
        assert_eq!(
            f.store
                .agent_commands
                .count_documents(doc! {})
                .await
                .unwrap(),
            prior
        );

        owner.drop_submit_head.store(true, Ordering::SeqCst);
        assert_unavailable(post(&path, uuid::Uuid::new_v4(), key).await.unwrap()).await;
        owner.drop_submit_head.store(false, Ordering::SeqCst);
        let receipt = post(&receipt_path, uuid::Uuid::new_v4(), key)
            .await
            .unwrap();
        assert_eq!(receipt.status(), reqwest::StatusCode::OK);
        let receipt = receipt.json::<Value>().await.unwrap();
        let response_id = receipt["receipt"]["response_id"].as_str().unwrap();

        let response = post(&path, request_id, key).await.unwrap();
        let response = assert_submit_ok(response).await;
        let command_id = receipt["receipt"]["command_id"].as_str().unwrap();
        assert_eq!(response.headers()["x-cma-command-id"], command_id);
        assert_eq!(response.headers()["x-cma-response-id"], response_id);
        let replay = post(&receipt_path, uuid::Uuid::new_v4(), key)
            .await
            .unwrap();
        assert_eq!(replay.status(), reqwest::StatusCode::OK);
        assert_eq!(replay.json::<Value>().await.unwrap(), receipt);
        assert_eq!(
            f.store
                .agent_commands
                .count_documents(doc! {})
                .await
                .unwrap(),
            prior + 1
        );
        complete_turn(
            &f,
            owner,
            &worker,
            command_id,
            response_id,
            response,
            &mut runtime_output,
        )
        .await;
        let snapshot = request(
            &client,
            &f,
            peer,
            &format!("/api/v2/responses/{response_id}"),
        )
        .send()
        .await
        .unwrap();
        assert_eq!(snapshot.status(), reqwest::StatusCode::OK);
        let snapshot = snapshot.json::<Value>().await.unwrap();
        assert_eq!(snapshot["id"], response_id);
        assert_eq!(snapshot["status"], "completed");
        assert_eq!(sends.load(Ordering::SeqCst), prior as usize + 1);
        let hash = format!("{:x}", Sha256::digest(request_id.to_string()));
        let rows: Vec<_> = output
            .events()
            .into_iter()
            .filter(|row| row["request_sha256"] == hash)
            .collect();
        assert!(
            rows.iter().any(|row| {
                row["branch"] == "public_handler_returned"
                    && row["hop"] == "receiving_peer"
                    && row["peer_verified"] == true
            }),
            "{rows:?}"
        );
        assert!(rows
            .iter()
            .any(|row| { row["branch"] == "peer_public_response" && row["hop"] == "ingress" }));
        assert!(rows.iter().all(|row| {
            row["route"] == "response_submit" && row["read_epoch"].as_u64() == Some(token.epoch)
        }));
        let emitted = String::from_utf8(output.0.lock().unwrap().clone()).unwrap();
        for private in [
            request_id.to_string(),
            key.to_string(),
            f.agent.id.to_string(),
            "synthetic trace body".into(),
        ] {
            assert!(!emitted.contains(&private));
        }
    }
    drop(replicas);
    f.close().await;
}

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn relay_open_trace_keeps_the_ingress_policy_across_header_delivery() {
    use cma_runtime_policy::{RuntimeSwitchKey::ObservationOpenTrace, Scope, SnapshotCell};
    use tokio::sync::oneshot;

    let output = Output::default();
    let dispatch = tracing::Dispatch::new(
        tracing_subscriber::fmt()
            .with_env_filter("cma::agent_manager::observation_open=debug")
            .with_writer(output.clone())
            .json()
            .finish(),
    );
    let (f, id) = retained(100).await;
    let replicas = traced_servers(&f, dispatch).await;
    let client = client();
    let path = format!("/api/v2/responses/{id}/events");
    let destination = replicas[0]
        .observation
        .destination(&f.agent.id, &f.agent.created_at)
        .await
        .unwrap();
    let owner = replicas
        .iter()
        .position(|r| r.address == destination.member.relay_address)
        .unwrap();
    let peer = 1 - owner;
    let cell = Arc::new(SnapshotCell::platform(Scope::AgentManager));
    replicas[peer]
        .relay
        .install_observation_policy(cell.clone());
    let epoch = uuid::Uuid::new_v4();
    let install = |revision, enabled| {
        crate::runtime_policy::install_test_policy(
            &cell,
            epoch,
            revision,
            [(ObservationOpenTrace, enabled)],
        )
    };
    install(1, false);
    for (enabled, next) in [
        (false, Some((2, true))),
        (true, Some((3, false))),
        (false, None),
    ] {
        let request_id = uuid::Uuid::new_v4().to_string();
        let digest = format!("{:x}", Sha256::digest(request_id.as_bytes()));
        let (entered, reached) = oneshot::channel();
        let (release, wait) = oneshot::channel();
        *replicas[owner].open_barrier.lock().await = Some(OpenBarrier {
            entered,
            release: wait,
        });
        let open = request(&client, &f, &replicas[peer], &path)
            .header("x-request-id", request_id)
            .send();
        tokio::pin!(open);
        tokio::select! {
            response = &mut open => panic!("relay did not wait for response headers: {response:?}"),
            result = tokio::time::timeout(Duration::from_secs(5), reached) => result.unwrap().unwrap(),
        }
        if let Some((revision, next_enabled)) = next {
            install(revision, next_enabled);
        }
        release.send(()).unwrap();
        let response = open.await.unwrap();
        assert_eq!(response.status(), reqwest::StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        let matching = output
            .events()
            .into_iter()
            .filter(|row| row["request_sha256"] == digest)
            .collect::<Vec<_>>();
        assert_eq!(matching.len(), usize::from(enabled), "{matching:?}");
        if let Some(trace) = matching.first() {
            assert_eq!(trace["branch"], "sse_opened");
            assert_eq!(trace["hop"], "ingress");
        }
    }
    drop(replicas);
    f.close().await;
}
