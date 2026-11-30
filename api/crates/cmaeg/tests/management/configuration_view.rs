use super::*;
use cmaeg_core::{
    channel::ChannelDefinition,
    seal::{open_blob, seal_blob},
};
use serde_json::Value;
use std::{sync::atomic::Ordering, time::Duration};

#[tokio::test]
async fn configuration_view_is_owner_only_and_read_only_even_when_writes_are_disabled() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let (base, stop, task) = app(&provider, &cma, &nyxid).await;
    let client = Client::new();
    let initial = created(&client, &base).await;
    let id = initial["channel_id"].as_str().unwrap();
    let record_id = initial["record_id"].as_str().unwrap();
    let stored = cma.records().remove(record_id).unwrap();
    let opened = open_blob(&key_ring(1), &stored.blob).unwrap();
    let mut definition: Value = serde_json::from_slice(&opened.payload).unwrap();
    definition["secrets"]["profile_revisions"] = json!({
        "current_revision": 1, "baseline_complete": true, "retained": []
    });
    let seed: ChannelDefinition = serde_json::from_value(definition).unwrap();
    seed.validate().unwrap();
    let blob = seal_blob(
        &key_ring(1),
        &serde_json::to_vec(&seed.to_blob_json()).unwrap(),
    )
    .unwrap();
    cma.seed(record_id, "alice", blob);

    let url = format!("{base}/v1/channels/{id}/configuration-view");
    let writes = cma.writes.load(Ordering::SeqCst);
    let provider_calls = provider.requests().len();
    for (token, status) in [(None, 401), (Some("token-bob"), 404)] {
        let request = client.get(&url);
        let response = match token {
            Some(token) => request.bearer_auth(token),
            None => request,
        }
        .send()
        .await
        .unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(
            response.headers()["content-type"],
            "application/problem+json"
        );
        let problem: Value = response.json().await.unwrap();
        assert!(problem.get("sources").is_none());
        assert!(problem.get("profile_revision").is_none());
    }
    let response = client
        .get(&url)
        .bearer_auth("token-alice")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let body: Value = response.json().await.unwrap();
    let document: Value = serde_json::from_str(&cmaeg::openapi::snapshot()).unwrap();
    let schema = json!({
        "$ref": "#/components/schemas/ChannelConfigurationView",
        "components": document["components"]
    });
    jsonschema::validator_for(&schema)
        .unwrap()
        .validate(&body)
        .unwrap();
    assert_eq!(body["channel_id"], id);
    assert_eq!(body["record_id"], record_id);
    assert_eq!(body["channel_version"], 1);
    assert_eq!(
        body["profile_revision"],
        json!({
            "consumer_id": "default",
            "scope": "future_partition_assignments",
            "availability": "disabled",
            "reason_code": "profile_revision_writes_disabled",
            "current_revision": 1,
            "profile_digest": seed.profile_digest,
            "baseline_complete": true,
            "editable_fields": [],
            "requires_new_agent_key": true,
            "restrictions": ["profile_revision_writes_disabled"]
        })
    );
    let source = &body["sources"][0];
    assert_eq!(source["source_id"], seed.sources[0].source_id().as_str());
    assert_eq!(source["identity_scope"].as_str().unwrap().len(), 64);
    assert_eq!(
        source["saved_admission"],
        create_body()["sources"][0]["admission"]
    );
    assert_eq!(source["identity_verification"], "platform_verified");
    assert_eq!(
        source["management"],
        json!({
            "authority": "unknown",
            "can_edit": false,
            "reason_code": "upstream_authority_unconfirmed"
        })
    );
    assert_eq!(source["sync"], json!({"status": "unknown"}));
    assert_eq!(source["effectivity"], json!({"status": "unconfirmed"}));
    let text = body.to_string();
    for private in [
        "nyx_agent_secret",
        "nyx_route_secret",
        "route-1",
        "nyx.example",
    ] {
        assert!(!text.contains(private));
    }
    assert_eq!(cma.writes.load(Ordering::SeqCst), writes);
    assert_eq!(provider.requests().len(), provider_calls);
    stop.send(()).unwrap();
    task.await.unwrap();
    provider.close().await;
    cma.close().await;
    nyxid.close().await;
}

#[tokio::test]
async fn configuration_view_refuses_a_record_version_change_during_observation() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let (base, stop, task) = app(&provider, &cma, &nyxid).await;
    let client = Client::new();
    let initial = created(&client, &base).await;
    let id = initial["channel_id"].as_str().unwrap();
    let record_id = cmaeg_core::ids::RecordId::new(initial["record_id"].as_str().unwrap()).unwrap();
    let stored = cma.records().remove(record_id.as_str()).unwrap();
    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    *cma.get_gate.lock().unwrap() = Some(gate.clone());
    let reads = cma.gets.load(Ordering::SeqCst);
    let request = client
        .get(format!("{base}/v1/channels/{id}/configuration-view"))
        .bearer_auth("token-alice");
    let pending = tokio::spawn(request.send());
    tokio::time::timeout(Duration::from_secs(2), async {
        while cma.gets.load(Ordering::SeqCst) < reads + 2 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let records = RecordClient::new(&cma.base_url, "cma-service").unwrap();
    assert_eq!(
        records
            .put(&record_id, "alice", &stored.blob, Some(stored.version))
            .await
            .unwrap(),
        stored.version + 1
    );
    gate.add_permits(1);
    let response = pending.await.unwrap().unwrap();
    assert_eq!(response.status(), 409);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let problem: Value = response.json().await.unwrap();
    assert_eq!(problem["code"], "conflict");
    assert!(problem.get("sources").is_none());
    stop.send(()).unwrap();
    task.await.unwrap();
    provider.close().await;
    cma.close().await;
    nyxid.close().await;
}
