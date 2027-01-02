use axum::{extract::State, routing::get, Json, Router};
use cma_gateway::gateway::connections::ChannelConnections;
use layer2_core::{bots::BotError, resource_access::ResourceOwner, SubjectId};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn connection_inventory_budgets_all_rows_before_validating_the_page() {
    let owner = ResourceOwner::Person {
        subject: SubjectId::new("visitor"),
    };
    let pending = (0..999)
        .map(|index| json!({"connection_ref":format!("pending-{index}"), "status":"pending"}))
        .collect::<Vec<_>>();
    let last_ready = json!({"connection_ref":"last-ready", "status":"ready"});
    let second_page = Arc::new(Mutex::new(json!({"items":[last_ready.clone()]})));
    let app = Router::new()
        .route(
            "/v1/channel-connections",
            get(
                move |uri: axum::http::Uri, State(later): State<Arc<Mutex<Value>>>| {
                    let rows = &pending;
                    let result = match uri.query() {
                        None => json!({"items":rows, "next_after":"final-page"}),
                        Some("after=final-page") => later.lock().unwrap().clone(),
                        _ => panic!("unexpected connection cursor"),
                    };
                    async move { ([("cmaeg-protocol-version", "1")], Json(result)) }
                },
            ),
        )
        .with_state(second_page.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = ChannelConnections::new(reqwest::Client::new(), &origin, &origin).unwrap();

    let listed = client.list("fixture", &owner).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].connection_ref, "last-ready");
    assert_eq!(listed[0].status, "ready");
    let invalid =
        json!({"connection_ref":"later", "status":"ready", "url":"http://channel.example"});
    *second_page.lock().unwrap() = json!({"items":[invalid.clone()]});
    assert!(matches!(
        client.list("fixture", &owner).await,
        Err(BotError::Forbidden)
    ));
    *second_page.lock().unwrap() = json!({"items":[last_ready,invalid]});
    assert!(matches!(
        client.list("fixture", &owner).await,
        Err(BotError::Unavailable)
    ));
    server.abort();
}

#[tokio::test]
async fn connection_receipt_binds_the_request_and_confines_setup_urls() {
    let owner = ResourceOwner::Person {
        subject: SubjectId::new("visitor"),
    };
    let requested = "00000000-0000-4000-8000-000000000001";
    let receipt = json!({
        "connection_ref":requested, "status":"ready",
        "setup_url":"https://gateway.example/connect/start/setup-1._x",
        "url":"https://channel.example/detail"
    });
    let response = Arc::new(Mutex::new(receipt.clone()));
    let app = Router::new()
        .fallback(|State(response): State<Arc<Mutex<Value>>>| async move {
            (
                [("cmaeg-protocol-version", "1")],
                Json(response.lock().unwrap().clone()),
            )
        })
        .with_state(response.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client =
        ChannelConnections::new(reqwest::Client::new(), &origin, "https://gateway.example")
            .unwrap();

    let got = client.get("fixture", &owner, requested).await.unwrap();
    assert_eq!(got.connection_ref, requested);
    assert_eq!(
        got.setup_url.as_deref(),
        Some("https://gateway.example/connect/start/setup-1._x")
    );
    assert_eq!(got.url.as_deref(), Some("https://channel.example/detail"));
    assert_eq!(
        client
            .create("fixture", &owner, requested, "event", "agent", None)
            .await
            .unwrap()
            .connection_ref,
        requested
    );
    let mut other = receipt.clone();
    other["connection_ref"] = "00000000-0000-4000-8000-000000000002".into();
    *response.lock().unwrap() = other;
    assert!(matches!(
        client.get("fixture", &owner, requested).await,
        Err(BotError::Forbidden)
    ));
    assert!(matches!(
        client
            .create("fixture", &owner, requested, "event", "agent", None)
            .await,
        Err(BotError::Forbidden),
    ));

    for (field, value, expected) in [
        (
            "setup_url",
            "https://different.example/connect/start/setup",
            BotError::Forbidden,
        ),
        (
            "setup_url",
            "https://gateway.example/connect/start/",
            BotError::Forbidden,
        ),
        (
            "setup_url",
            "https://gateway.example/connect/start/setup/other",
            BotError::Forbidden,
        ),
        (
            "setup_url",
            "https://gateway.example/connect/starting/setup",
            BotError::Forbidden,
        ),
        (
            "setup_url",
            "https://gateway.example/connect/start/setup%2Fother",
            BotError::Forbidden,
        ),
        (
            "setup_url",
            "https://gateway.example/connect/start/setup?other=1",
            BotError::Forbidden,
        ),
        (
            "setup_url",
            "https://gateway.example/connect/start/setup#fragment",
            BotError::Forbidden,
        ),
        ("setup_url", "not a URL", BotError::Unavailable),
        ("url", "http://channel.example/detail", BotError::Forbidden),
        (
            "url",
            "https://visitor@channel.example/detail",
            BotError::Forbidden,
        ),
    ] {
        let mut changed = receipt.clone();
        changed[field] = value.into();
        *response.lock().unwrap() = changed;
        assert_eq!(
            client.get("fixture", &owner, requested).await.err(),
            Some(expected),
            "{value}"
        );
    }
    for (changed, expected) in [
        (
            json!({"connection_ref":"..", "status":"ready", "url":"http://channel.example"}),
            BotError::Unavailable,
        ),
        (
            json!({"connection_ref":requested, "status":"", "setup_url":"https://other.example/"}),
            BotError::Unavailable,
        ),
        (
            json!({"connection_ref":requested, "status":"ready", "label":"é".repeat(129), "url":"http://channel.example"}),
            BotError::Unavailable,
        ),
        (
            json!({"connection_ref":requested, "status":"ready", "setup_url":"bad", "url":"http://channel.example"}),
            BotError::Unavailable,
        ),
        (
            json!({"connection_ref":requested, "status":"ready", "setup_url":"https://other.example/", "url":"bad"}),
            BotError::Forbidden,
        ),
        (
            json!({"connection_ref":requested, "status":"ready", "url":"bad"}),
            BotError::Unavailable,
        ),
        (
            json!({"connection_ref":requested, "status":"ready", "url":"https://a:b@channel.example"}),
            BotError::Forbidden,
        ),
    ] {
        *response.lock().unwrap() = changed;
        assert_eq!(
            client.get("fixture", &owner, requested).await.err(),
            Some(expected)
        );
    }
    let client = client
        .with_public_api_aliases(&["https://alias.example/path/".into()])
        .unwrap();
    let mut alias = receipt;
    alias["setup_url"] = "https://alias.example/path/connect/start/setup-1._x".into();
    *response.lock().unwrap() = alias;
    assert_eq!(
        client
            .get("fixture", &owner, requested)
            .await
            .unwrap()
            .setup_url
            .as_deref(),
        Some("https://alias.example/path/connect/start/setup-1._x"),
    );
    server.abort();
}

#[tokio::test]
async fn connection_inventory_rejects_reused_references_and_caps_pages() {
    #[derive(Default)]
    struct Pages {
        responses: Vec<Value>,
        seen: Vec<Option<String>>,
    }

    let pages = Arc::new(Mutex::new(Pages::default()));
    let app = Router::new()
        .route(
            "/v1/channel-connections",
            get(
                |uri: axum::http::Uri, State(pages): State<Arc<Mutex<Pages>>>| async move {
                    let mut pages = pages.lock().unwrap();
                    let response = pages.responses[pages.seen.len()].clone();
                    pages.seen.push(uri.query().map(ToOwned::to_owned));
                    ([("cmaeg-protocol-version", "1")], Json(response))
                },
            ),
        )
        .with_state(pages.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = ChannelConnections::new(reqwest::Client::new(), &origin, &origin).unwrap();
    let owner = ResourceOwner::Person {
        subject: SubjectId::new("visitor"),
    };
    let row = json!({"connection_ref":"first", "status":"ready"});
    let configure = |responses| {
        *pages.lock().unwrap() = Pages {
            responses,
            seen: vec![],
        }
    };

    configure(vec![
        json!({"items":[row.clone()], "next_after":"next"}),
        json!({"items":[row.clone()]}),
    ]);
    assert!(matches!(
        client.list("fixture", &owner).await,
        Err(BotError::Unavailable)
    ));
    assert_eq!(
        pages.lock().unwrap().seen,
        [None, Some("after=next".into())]
    );

    configure(vec![
        json!({"items":[], "next_after":"same"}),
        json!({"items":[], "next_after":"same"}),
    ]);
    assert!(matches!(
        client.list("fixture", &owner).await,
        Err(BotError::Unavailable)
    ));
    assert_eq!(
        pages.lock().unwrap().seen,
        [None, Some("after=same".into())]
    );

    let mut final_page = (1..=20)
        .map(|page| json!({"items":[], "next_after":format!("page-{page}")}))
        .collect::<Vec<_>>();
    configure(final_page.clone());
    assert!(matches!(
        client.list("fixture", &owner).await,
        Err(BotError::Unavailable)
    ));
    assert_eq!(pages.lock().unwrap().seen.len(), 20);
    final_page[19] = json!({"items":[row, {"connection_ref":"pending", "status":"pending"}]});
    configure(final_page);
    let ready = client.list("fixture", &owner).await.unwrap();
    assert_eq!(ready.len(), 1);
    assert_eq!(ready[0].connection_ref, "first");
    assert_eq!(pages.lock().unwrap().seen[19], Some("after=page-19".into()));
    server.abort();
}
