use super::{credential, replicas::replay_provider, Fixture, Process};
use crate::{fake_nyxid_reply::FakeReply, runner_process::database::DatabaseFixture};
use cmaeg_core::channel::Secret;
use serde_json::{json, Value};
use std::{path::Path, sync::Arc, time::Duration};

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn executable_gates_custom_sync_for_durable_and_profile_guarded_channels() {
    for replicas in [false, true] {
        for durable in [false, true] {
            run(replicas, durable).await;
        }
    }
}

async fn run(replicas: bool, durable: bool) {
    let provider = replay_provider::HttpServer::start().await;
    {
        let mut memory = provider.memory.lock().unwrap();
        memory.config.mirror_replay_metadata = true;
        let response = |status| {
            json!({
                "id":"resp_accepted","object":"response","status":status,
                "conversation":{"id":"agt_native"},"metadata":{},"output":[]
            })
        };
        memory.config.replay_frames = Some(vec![
            json!({"type":"response.created","sequence_number":0,"response":response("queued")}),
            json!({"type":"response.output_text.delta","sequence_number":1,"item_id":"m","delta":"fixture answer"}),
            json!({"type":"response.completed","sequence_number":2,"response":response("completed")}),
        ]);
    }
    let providers = json!([{
        "slug":"cma_codex","base_url":provider.base,"kind":"responses_http","max_inflight":1,
        "paths":{"agent_card":"/card","binding":"/bindings/{binding_id}",
        "conversation":"/bindings/{binding_id}/conversations/{conversation_id}",
        "responses":"/api/v2/responses",
        "recovery":{"response":"/api/v2/responses/{response_id}","events":"/api/v2/responses/{response_id}/events"}}
    }]);
    let relay = FakeReply::start(vec![]).await;
    let secret = Secret::new(uuid::Uuid::new_v4().to_string());
    let mut fixture = Fixture::new(
        |definition| {
            credential(definition);
            definition["reply"]["auto_final"] = true.into();
            definition["sources"] =
                json!([{"type":"custom","auth":{"type":"hmac","key_id":"ingress"}}]);
            definition["reply"]["sinks"] = json!([{"type":"sync"}]);
            definition["secrets"]["hmac_secrets"] = json!([["ingress", secret.as_str()]]);
            definition["partition"]["key"] = "per_event".into();
            definition["durable_custom_execution"] = durable.into();
            if durable {
                definition["routing"] = json!({
                    "version":1, "default_consumer":{"name":"default","non_human":true},
                    "default_targets":["default"]
                });
            }
        },
        Default::default(),
    )
    .await;
    let binary = Path::new(env!("CARGO_BIN_EXE_cmaeg"));
    let database = Arc::new(if replicas {
        DatabaseFixture::replicas(binary).await
    } else {
        DatabaseFixture::new(binary).await
    });
    let mut process = Process::with_providers(
        &mut fixture,
        providers,
        20_000,
        &relay.base,
        &[
            ("CMAEG_ROUTED_RECOVERY_ENABLED", "true"),
            ("CMAEG_ROUTED_ADMISSION_ENABLED", "true"),
            ("CMAEG_CHANNEL_PROFILE_REVISIONS_ENABLED", "true"),
            ("CMAEG_CHANNEL_MUTATION_CUSTODY_ENABLED", "true"),
            (
                "CMAEG_REPLICAS_ENABLED",
                if replicas { "true" } else { "false" },
            ),
            ("CMAEG_PUBLIC_URL", "http://127.0.0.1:18998"),
            ("CMAEG_HOST_REPLICAS", "1"),
            ("CMAEG_HOST_ORDINAL", "1"),
        ],
        Some(database.clone()),
    )
    .await;
    let body = json!({
        "specversion":"1.0","id":"routed-custom-fixture","type":"test.event",
        "source":"https://events.example","data":{"message":"hello"}
    })
    .to_string();
    let timestamp = time::OffsetDateTime::now_utc().unix_timestamp().to_string();
    let signature =
        cmaeg::auth::webhook::signature(&secret, "delivery-1", &timestamp, body.as_bytes());
    let response = fixture
        .client
        .post(format!(
            "{}/v1/channels/{}/events?mode=stream",
            process.base, fixture.id
        ))
        .header("content-type", "application/cloudevents+json")
        .header("webhook-id", "delivery-1")
        .header("webhook-timestamp", timestamp)
        .header("webhook-signature", signature)
        .body(body)
        .timeout(Duration::from_secs(25))
        .send()
        .await
        .unwrap();
    if replicas {
        assert_eq!(response.status(), 200, "durable={durable}");
        let frames = response.text().await.unwrap();
        assert_eq!(frames.matches("event: cmaeg.completed").count(), 1);
        assert!(frames.contains("routed-custom-fixture"));
        assert!(frames.contains("fixture answer"));
    } else {
        assert_eq!(response.status(), 503, "durable={durable}");
        let refusal: Value = response.json().await.unwrap();
        assert_eq!(refusal["detail"], "routed_sync_delivery_unavailable");
    }
    process.terminate().await;
    assert!(process.wait().await.unwrap().success());
    assert_eq!(
        provider
            .seen()
            .iter()
            .filter(|request| request.method == "POST")
            .count(),
        usize::from(replicas)
    );
    if !replicas {
        assert!(provider
            .seen()
            .iter()
            .all(|request| request.method != "PUT"));
    }
    database
        .admin
        .database(&database.name)
        .drop()
        .await
        .unwrap();
}
