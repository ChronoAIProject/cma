use super::*;

#[tokio::test]
async fn pinned_profile_refuses_ordinary_updates_and_keeps_revision_writes_default_off() {
    let provider = FakeProvider::start(FakeProviderConfig {
        binding_failures: [
            (
                1,
                (
                    409,
                    json!({"code":"binding_skill_version_update_unsupported"}),
                ),
            ),
            (
                2,
                (409, json!({"code":"binding_reconfiguration_unsupported"})),
            ),
        ]
        .into(),
        ..Default::default()
    })
    .await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let (base, stop, task) = app(&provider, &cma, &nyxid).await;
    let client = Client::new();
    let mut input = create_body();
    let context = &mut input["profile"]["context"];
    context["system_prompt"] = "Prompt v1".into();
    context["skills"] = json!([{"source":"ornn","id":"fixture-skill","version":"1.0.0"}]);
    let (url, mut update) = create_scope_channel(&client, &base, input).await;
    let initial_version = update["expected_version"].clone();
    let before: Value = client
        .get(&url)
        .bearer_auth("token-alice")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let initial_record = cma.records();
    assert_eq!(initial_record.len(), 1);
    assert_eq!(provider.requests().len(), 1);

    update["profile"]["context"]["skills"][0]["version"] = "2.0.0".into();
    let response = put_channel(&client, &url, &update).await;
    assert_eq!(response.status(), 409);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let problem: Value = response.json().await.unwrap();
    assert_eq!(problem["code"], "conflict");
    assert!(problem["detail"]
        .as_str()
        .unwrap()
        .contains("selected skill version"));

    update["profile"]["context"]["system_prompt"] = "Prompt v2".into();
    let response = put_channel(&client, &url, &update).await;
    assert_eq!(response.status(), 409);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let problem: Value = response.json().await.unwrap();
    assert_eq!(problem["code"], "provider_rejected");
    assert!(problem["detail"]
        .as_str()
        .unwrap()
        .contains("configuration is pinned"));

    for (method, endpoint, body) in [
        (
            reqwest::Method::POST,
            "profile-revisions/baseline",
            json!({"expected_version":initial_version}),
        ),
        (
            reqwest::Method::PUT,
            "profile-revisions",
            json!({
                "expected_version":initial_version,
                "profile":update["profile"],
                "agent_key":uuid::Uuid::new_v4().to_string(),
            }),
        ),
    ] {
        let response = client
            .request(method, format!("{url}/{endpoint}"))
            .bearer_auth("token-alice")
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 400);
        assert_eq!(response.headers()["cache-control"], "no-store");
        let problem: Value = response.json().await.unwrap();
        assert!(problem["detail"]
            .as_str()
            .unwrap()
            .contains("profile revision writes are disabled"));
    }
    assert_eq!(provider.requests().len(), 3);
    let retained: Value = client
        .get(&url)
        .bearer_auth("token-alice")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(retained["version"], initial_version);
    assert_eq!(retained["definition"], before["definition"]);
    let stored = cma.records();
    assert_eq!(stored.len(), initial_record.len());
    for (id, record) in initial_record {
        assert_eq!(stored[&id].blob, record.blob);
        assert_eq!(stored[&id].version, record.version);
    }

    let response = client
        .post(format!("{url}/test"))
        .bearer_auth("token-alice")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let requests = provider.requests();
    assert_eq!(requests[0].path, requests[1].path);
    assert_eq!(requests[0].path, requests[2].path);
    assert!(requests[3]
        .path
        .starts_with(&format!("{}/conversations/", requests[0].path)));
    assert_eq!(requests[3].method, "PUT");
    let original: Value = serde_json::from_str(&requests[0].body).unwrap();
    let attempted: Value = serde_json::from_str(&requests[2].body).unwrap();
    assert_eq!(original["profile"]["context"]["system_prompt"], "Prompt v1");
    assert_eq!(
        original["profile"]["context"]["skills"][0]["version"],
        "1.0.0"
    );
    assert_eq!(
        attempted["profile"]["context"]["system_prompt"],
        "Prompt v2"
    );
    assert_eq!(
        attempted["profile"]["context"]["skills"][0]["version"],
        "2.0.0"
    );
    assert_ne!(original["profile_digest"], attempted["profile_digest"]);
    stop.send(()).unwrap();
    task.await.unwrap();
    provider.close().await;
    cma.close().await;
    nyxid.close().await;
}
