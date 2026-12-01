use super::*;
use cmaeg_core::{
    channel::ChannelDefinition,
    ids::RecordId,
    profile::canonical_json,
    seal::{open_blob, seal_blob},
};
use serde_json::Value;

#[tokio::test]
async fn large_channel_can_save_again_after_its_update_receipt_expires() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let keys = key_ring(1);
    let mut state = management_state(&provider, &cma, &nyxid, key_ring(1));
    state.channel_update_receipts_enabled = true;
    let records = state.records.clone();
    let (origin, stop, task) = serve_app(state).await;
    let client = Client::new();
    let mut body = create_body();
    let created = json_response(
        client
            .post(format!("{origin}/v1/channels"))
            .bearer_auth("token-alice")
            .json(&body),
        201,
    )
    .await;
    let url = format!(
        "{origin}/v1/channels/{}",
        created["channel_id"].as_str().unwrap()
    );
    let record_id = RecordId::new(created["record_id"].as_str().unwrap()).unwrap();
    let put = || client.put(&url).bearer_auth("token-alice");

    body.as_object_mut().unwrap().remove("record_id");
    body["expected_version"] = created["version"].clone();
    // The unkeyed path can establish a large, valid channel before its first receipt.
    body["credentials"]["agent_key"] = json!("x".repeat(10_000));
    body["profile"]["context"]["system_prompt"] = json!("p".repeat(4_500));
    let enlarged = json_response(put().json(&body), 200).await;
    body.as_object_mut().unwrap().remove("credentials");
    body["expected_version"] = enlarged["version"].clone();
    body["name"] = json!("First saved update");
    let saved = json_response(put().header("Idempotency-Key", "first").json(&body), 200).await;
    let original_request = body.clone();
    let original = &cma.records()[record_id.as_str()];
    let mut definition: ChannelDefinition =
        serde_json::from_slice(&open_blob(&keys, &original.blob).unwrap().payload).unwrap();
    assert_eq!(definition.secrets.update_receipts.len(), 1);
    assert_eq!(provider.requests().len(), 3);

    body["expected_version"] = saved["version"].clone();
    body["name"] = json!("Second saved update");
    let refused = json_response(put().header("Idempotency-Key", "second").json(&body), 400).await;
    assert!(refused["detail"].as_str().unwrap().contains("size limit"));
    assert_eq!(provider.requests().len(), 3);
    assert_eq!(cma.records()[record_id.as_str()].blob, original.blob);
    assert_eq!(cma.records()[record_id.as_str()].version, original.version);
    assert_eq!(
        json_response(
            put()
                .header("Idempotency-Key", "first")
                .json(&original_request),
            200
        )
        .await,
        saved
    );

    // Advance just this fixture receipt through expiry while preserving the outer record and CAS.
    definition.secrets.update_receipts[0].expires_at = 1;
    let blob = seal_blob(&keys, canonical_json(definition.to_blob_json()).as_bytes()).unwrap();
    let version = records
        .put(&record_id, &original.owner, &blob, Some(original.version))
        .await
        .unwrap();
    body["expected_version"] = json!(version);
    let updated = json_response(put().header("Idempotency-Key", "second").json(&body), 200).await;
    assert_eq!(updated["definition"]["name"], "Second saved update");
    assert_eq!(updated["version"], version + 4);
    assert_eq!(provider.requests().len(), 4);

    let current = &cma.records()[record_id.as_str()];
    let definition: ChannelDefinition =
        serde_json::from_slice(&open_blob(&keys, &current.blob).unwrap().payload).unwrap();
    assert!(definition.mutation.is_none());
    let [receipt] = definition.secrets.update_receipts.as_slice() else {
        panic!("the saved channel must carry just the new receipt");
    };
    assert_eq!(receipt.result, updated);
    json_response(
        put()
            .header("Idempotency-Key", "first")
            .json(&original_request),
        409,
    )
    .await;
    assert_eq!(
        json_response(put().header("Idempotency-Key", "second").json(&body), 200).await,
        updated
    );
    assert_eq!(provider.requests().len(), 4);
    stop.send(()).unwrap();
    task.await.unwrap();
    provider.close().await;
    cma.close().await;
    nyxid.close().await;
}

async fn json_response(request: reqwest::RequestBuilder, expected: u16) -> Value {
    let response = request.send().await.unwrap();
    let status = response.status();
    let body: Value = response.json().await.unwrap();
    assert_eq!(status, expected, "{body}");
    body
}
