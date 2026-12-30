use super::*;

#[tokio::test]
async fn service_catalog_search_requires_opt_in_and_confirmed_machine_authority() {
    let stub = Stub::new(false);
    let list = rpc("tools/list", json!({}));
    let lookup = |arguments| {
        rpc(
            "tools/call",
            json!({"name":"service_catalog_search","arguments":arguments}),
        )
    };
    let send = |app: Router, rpc| app.oneshot(request(&stub, &rpc));
    let tools = |value: Value| {
        value["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "service_catalog_search")
    };
    assert!(!tools(
        body(send(stub.router(), list.clone()).await.unwrap()).await
    ));

    stub.catalog.store(true, Ordering::SeqCst);
    let app = stub.router();
    assert!(tools(body(send(app.clone(), list).await.unwrap()).await));
    let valid = lookup(json!({"slug":"notes"}));
    assert_eq!(
        send(app.clone(), valid.clone()).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(stub.searches.load(Ordering::SeqCst), 0);

    stub.confirmed.store(true, Ordering::SeqCst);
    let invalid = lookup(json!({"query":"notes","slug":"notes"}));
    let refused = body(send(app.clone(), invalid).await.unwrap()).await;
    assert_eq!(refused["error"]["code"], -32602);
    assert_eq!(stub.searches.load(Ordering::SeqCst), 0);

    let found = body(send(app, valid).await.unwrap()).await;
    let result = &found["result"];
    assert_eq!(
        result["structuredContent"],
        json!({"status":"found","items":[{"catalog_id":"catalog-notes","slug":"notes",
            "name":"Notes","requestable":true,"granted":false}],"more":false})
    );
    assert_eq!(
        serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap(),
        result["structuredContent"],
    );
    assert_eq!(stub.searches.load(Ordering::SeqCst), 1);
    assert!(stub.proposals.lock().unwrap().is_empty());
}
