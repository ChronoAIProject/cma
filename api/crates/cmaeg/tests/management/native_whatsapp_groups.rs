use super::*;
#[tokio::test]
async fn native_whatsapp_groups_require_an_approved_phone_before_any_write() {
    for approved in [false, true] {
        let provider = FakeProvider::start(FakeProviderConfig::default()).await;
        let cma = FakeCma::start(false).await;
        let nyxid = FakeNyxid::start().await;
        let (mut state, _) = state(&provider, &cma, &nyxid, true);
        let graph = Arc::new(Graph {
            valid: true,
            oba: approved,
            calls: AtomicUsize::new(0),
            methods: Mutex::default(),
        });
        state.whatsapp = Some(Arc::new(
            GraphClient::production()
                .unwrap()
                .with_transport(graph.clone()),
        ));
        let (base, stop, task) = serve_app(state).await;
        let mut input = body();
        input["sources"][0]["group_ids"] = json!(["group-fixture"]);
        let response = post(&base, &input).await;
        assert_eq!(
            response.status(),
            if approved { 201 } else { 400 },
            "approved {approved}: {}",
            response.text().await.unwrap()
        );
        assert_eq!(
            graph.calls.load(Ordering::SeqCst),
            if approved { 5 } else { 3 }
        );
        assert!(graph
            .methods
            .lock()
            .unwrap()
            .iter()
            .all(|method| *method == Method::GET));
        if !approved {
            assert!(cma.records().is_empty());
            assert!(provider.requests().is_empty());
        }
        stop.send(()).unwrap();
        task.await.unwrap();
    }
}
#[tokio::test]
async fn native_whatsapp_group_removal_needs_no_meta_availability() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let (enabled, _) = state(&provider, &cma, &nyxid, true);
    let (base, stop, task) = serve_app(enabled).await;
    let mut input = body();
    input["sources"][0]["group_ids"] = json!(["group-fixture"]);
    let response = post(&base, &input).await;
    assert_eq!(response.status(), 201);
    let created: Value = response.json().await.unwrap();
    stop.send(()).unwrap();
    task.await.unwrap();
    let (disabled, graph) = state(&provider, &cma, &nyxid, false);
    let (base, stop, task) = serve_app(disabled).await;
    input.as_object_mut().unwrap().remove("record_id");
    input["credentials"]
        .as_object_mut()
        .unwrap()
        .remove("whatsapp");
    input["sources"][0]
        .as_object_mut()
        .unwrap()
        .remove("group_ids");
    let stale_version = created["version"].as_u64().unwrap() + 1;
    input["expected_version"] = json!(stale_version);
    let url = format!(
        "{base}/v1/channels/{}",
        created["channel_id"].as_str().unwrap()
    );
    let response = Client::new()
        .put(&url)
        .bearer_auth("token-alice")
        .json(&input)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 409, "{}", response.text().await.unwrap());
    assert_eq!(graph.calls.load(Ordering::SeqCst), 0);

    input["expected_version"] = created["version"].clone();
    let response = Client::new()
        .put(url)
        .bearer_auth("token-alice")
        .json(&input)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200, "{}", response.text().await.unwrap());
    assert_eq!(graph.calls.load(Ordering::SeqCst), 0);
    stop.send(()).unwrap();
    task.await.unwrap();
}
