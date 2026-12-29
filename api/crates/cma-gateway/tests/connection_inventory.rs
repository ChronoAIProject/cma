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
