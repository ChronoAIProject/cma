use super::*;
use axum::http::{header, HeaderMap, Uri};
use layer2_core::agent_ownership::OwnershipToken;

#[tokio::test]
#[ignore = "requires the disposable Mongo replica-set runner"]
async fn observation_reselection_rejects_old_signed_posts_before_command_admission() {
    for agent_path in [true, false] {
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
        for replica in &replicas {
            replica.relay.enable_observation_open_trace();
        }
        let client = client();
        let destination = replicas[0]
            .observation
            .destination(&f.agent.id, &f.agent.created_at)
            .await
            .unwrap();
        let original = &destination.authority.token;
        let old = replicas
            .iter()
            .find(|server| server.coordinator.instance_id == original.instance_id)
            .unwrap();
        let receiver = replicas
            .iter()
            .find(|server| server.coordinator.instance_id != original.instance_id)
            .unwrap();
        let old_proof = OwnershipToken {
            protocol: PROTOCOL_VERSION,
            agent_id: f.agent.id.clone(),
            instance_id: original.instance_id.clone(),
            epoch: original.epoch,
        };
        let old_epoch = OwnershipToken {
            instance_id: receiver.coordinator.instance_id.clone(),
            ..old_proof.clone()
        };
        let path: Uri = if agent_path {
            format!("/api/v2/agents/{}/responses", f.agent.id)
        } else {
            "/api/v2/responses".into()
        }
        .parse()
        .unwrap();
        let body = serde_json::to_vec(&serde_json::json!({
            "conversation": {"id": f.agent.id.as_str()},
            "input": "fixture follow-up",
            "stream": true
        }))
        .unwrap();
        let key = uuid::Uuid::new_v4().to_string();
        let signed = |token: &OwnershipToken| {
            let mut headers = HeaderMap::new();
            headers.insert(
                header::AUTHORIZATION,
                format!("Bearer observer:{}", f.agent.owner)
                    .parse()
                    .unwrap(),
            );
            headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
            headers.insert("idempotency-key", key.parse().unwrap());
            receiver
                .relay
                .observation_fixture_post_headers(token, &path, headers, &body)
        };
        let pending = [signed(&old_proof), signed(&old_epoch)];

        old.coordinator.begin_drain().await;
        let leases = f
            .client
            .database(&f.name)
            .collection::<Document>(crate::store::agent_observation::COLLECTION);
        let filter = doc! {"_id": f.agent.id.as_str()};
        assert!(leases
            .find_one(doc! {
                "_id": f.agent.id.as_str(), "epoch": original.epoch as i64,
                "$expr": {"$gt": ["$expires_at", "$$NOW"]}
            })
            .await
            .unwrap()
            .is_some());
        let agent_events = format!("/api/v2/agents/{}/events?follow=false", f.agent.id);
        let opened = request(&client, &f, receiver, &agent_events)
            .send()
            .await
            .unwrap();
        assert_eq!(opened.status(), reqwest::StatusCode::OK);
        opened.bytes().await.unwrap();
        let current = receiver
            .observation
            .peer_destination(&f.agent.id, &f.agent.created_at)
            .await
            .unwrap();
        assert_eq!(current.authority.token.instance_id, old_epoch.instance_id);
        assert_eq!(current.authority.token.epoch, original.epoch + 1);
        let retained = leases.find_one(filter.clone()).await.unwrap();

        let post = |headers| {
            client
                .post(format!("{}{path}", receiver.address))
                .headers(headers)
                .body(body.clone())
                .send()
        };
        for (index, headers) in pending.into_iter().enumerate() {
            let digest = format!("{:x}", Sha256::digest(headers["x-request-id"].as_bytes()));
            let response = post(headers).await.unwrap();
            assert!(response.headers().get("x-cma-command-id").is_none());
            assert!(response.headers().get("x-cma-response-id").is_none());
            assert_unavailable(response).await;
            let rows: Vec<_> = output
                .events()
                .into_iter()
                .filter(|row| row["request_sha256"] == digest)
                .collect();
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert_eq!(rows[0]["branch"], "peer_owner_mismatch");
            assert_eq!(rows[0]["hop"], "receiving_peer");
            assert_eq!(rows[0]["peer_verified"], true);
            assert_eq!(rows[0]["signed_epoch"], original.epoch);
            if index == 0 {
                assert!(rows[0]["read_epoch"].is_null());
            } else {
                assert_eq!(rows[0]["read_epoch"], current.authority.token.epoch);
            }
            assert_eq!(leases.find_one(filter.clone()).await.unwrap(), retained);
            assert_eq!(
                f.store
                    .agent_commands
                    .count_documents(doc! {})
                    .await
                    .unwrap(),
                0
            );
            assert_eq!(sends.load(Ordering::SeqCst), 0);
        }

        let new_token = OwnershipToken {
            epoch: current.authority.token.epoch,
            ..old_epoch
        };
        let response = assert_submit_ok(post(signed(&new_token)).await.unwrap()).await;
        let command_id = response.headers()["x-cma-command-id"]
            .to_str()
            .unwrap()
            .to_owned();
        let response_id = response.headers()["x-cma-response-id"]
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
            receiver,
            &worker,
            &command_id,
            &response_id,
            response,
            &mut runtime_output,
        )
        .await;
        assert_eq!(
            f.store
                .agent_commands
                .count_documents(doc! {})
                .await
                .unwrap(),
            1
        );
        assert_eq!(sends.load(Ordering::SeqCst), 1);
        drop(replicas);
        f.close().await;
    }
}
