//! Disabled native setup must refuse before platform or agent-provider calls.
use super::*;

#[tokio::test]
async fn native_lark_authoring_requires_owner_and_current_version() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let (state, platform) = state(&provider, &cma, &nyxid);
    let (base, stop, task) = serve_app(state).await;
    let input = body("lark");
    let client = Client::new();
    assert_eq!(
        client
            .post(format!("{base}/v1/channels"))
            .json(&input)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    assert_eq!(platform.calls.load(Ordering::SeqCst), 0);
    let saved = create(&base, &input).await;
    let mut request = opt_out(&input, &saved);
    assert_eq!(
        client
            .put(format!(
                "{base}/v1/channels/{}",
                saved["channel_id"].as_str().unwrap()
            ))
            .bearer_auth("token-bob")
            .json(&request)
            .send()
            .await
            .unwrap()
            .status(),
        404
    );
    assert_eq!(update(&base, &saved, &request).await.status(), 200);
    request["expected_version"] = saved["version"].clone();
    assert_eq!(update(&base, &saved, &request).await.status(), 409);
    assert_eq!(platform.calls.load(Ordering::SeqCst), 2);
    stop.send(()).unwrap();
    task.await.unwrap();
    provider.close().await;
    cma.close().await;
    nyxid.close().await;
}

#[tokio::test]
async fn disabled_lark_and_feishu_creation_has_no_external_effects() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    for region in ["lark", "feishu"] {
        let (mut state, platform) = state(&provider, &cma, &nyxid);
        state.native_lark_admission_enabled = false;
        let (base, stop, task) = serve_app(state).await;
        let response = Client::new()
            .post(format!("{base}/v1/channels"))
            .bearer_auth("token-alice")
            .json(&body(region))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400, "{region}");
        let problem: Value = response.json().await.unwrap();
        assert_eq!(problem["code"], "invalid_request", "{region}");
        assert_eq!(platform.calls.load(Ordering::SeqCst), 0);
        assert!(provider.requests().is_empty());
        assert!(cma.records().is_empty());
        stop.send(()).unwrap();
        task.await.unwrap();
    }
    provider.close().await;
    cma.close().await;
    nyxid.close().await;
}
