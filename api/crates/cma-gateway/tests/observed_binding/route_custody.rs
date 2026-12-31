use super::bot;

#[path = "removal_membership.rs"]
mod removal_membership;
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use cma_gateway::gateway::nyxid::NyxidClient;
use layer2_core::bots::{BotError, BotRemovalOutcome};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Provider {
    routes: Vec<Value>,
    keys: Vec<Value>,
    puts: Vec<(String, Value)>,
    deletes: Vec<String>,
    callback_reply: Value,
    callbacks: Vec<(String, Value)>,
}

async fn serve() -> (
    NyxidClient,
    Arc<Mutex<Provider>>,
    tokio::task::JoinHandle<()>,
) {
    let provider = Arc::new(Mutex::new(Provider::default()));
    let app = Router::new()
        .route(
            "/api/v1/channel-conversations",
            get(|State(provider): State<Arc<Mutex<Provider>>>| async move {
                let provider = provider.lock().unwrap();
                Json(json!({"total": provider.routes.len(), "conversations": provider.routes}))
            }),
        )
        .route(
            "/api/v1/channel-conversations/{id}",
            axum::routing::put(
                |State(provider): State<Arc<Mutex<Provider>>>,
                 Path(id): Path<String>,
                 Json(body): Json<Value>| async move {
                    let mut provider = provider.lock().unwrap();
                    let updated = provider
                        .routes
                        .iter_mut()
                        .find(|row| row["id"] == id)
                        .unwrap();
                    updated["agent_api_key_id"] = body["agent_api_key_id"].clone();
                    let result = updated.clone();
                    provider.puts.push((id, body));
                    Json(result)
                },
            ),
        )
        .route(
            "/api/v1/api-keys",
            get(|State(provider): State<Arc<Mutex<Provider>>>| async move {
                Json(json!({"keys": provider.lock().unwrap().keys}))
            }),
        )
        .route(
            "/api/v1/api-keys/{id}",
            get(
                |State(provider): State<Arc<Mutex<Provider>>>, Path(id): Path<String>| async move {
                    Json(
                        provider
                            .lock()
                            .unwrap()
                            .keys
                            .iter()
                            .find(|row| row["id"] == id)
                            .unwrap()
                            .clone(),
                    )
                },
            )
            .put(
                |State(provider): State<Arc<Mutex<Provider>>>,
                 Path(id): Path<String>,
                 Json(body): Json<Value>| async move {
                    let mut provider = provider.lock().unwrap();
                    provider.callbacks.push((id, body));
                    Json(provider.callback_reply.clone())
                },
            )
            .delete(
                |State(provider): State<Arc<Mutex<Provider>>>, Path(id): Path<String>| async move {
                    provider.lock().unwrap().deletes.push(id);
                    StatusCode::NO_CONTENT
                },
            ),
        )
        .with_state(provider.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        NyxidClient {
            http: reqwest::Client::new(),
            base,
        },
        provider,
        task,
    )
}

fn route(id: &str, bot: &str, key: &str) -> Value {
    json!({
        "id":id, "channel_bot_id":bot, "platform":"telegram", "agent_api_key_id":key,
        "platform_conversation_id":"*", "default_agent":true, "is_active":false,
    })
}

#[tokio::test]
async fn route_key_update_requires_the_exact_current_row() {
    let (client, provider, task) = serve().await;
    let mut bot = bot();
    bot.request.external_bot_id = "bot-fixture".into();
    let desired = "retained-route";
    let held = ["held-key".into()];
    let decoy = route("other-route", "bot-fixture", "held-key");
    provider.lock().unwrap().routes = vec![decoy.clone()];
    assert_eq!(
        client
            .set_route_key("fixture", &bot, desired, "new-key", &held, None)
            .await,
        Err(BotError::Unavailable),
    );
    provider.lock().unwrap().routes = vec![decoy.clone(), route(desired, "other-bot", "held-key")];
    assert_eq!(
        client
            .set_route_key("fixture", &bot, desired, "new-key", &held, None)
            .await,
        Err(BotError::Invalid(
            "route ownership or routing conflicts with this bot".into()
        )),
    );
    assert!(provider.lock().unwrap().puts.is_empty());
    provider.lock().unwrap().routes =
        vec![decoy.clone(), route(desired, "bot-fixture", "held-key")];
    assert_eq!(
        client
            .set_route_key("fixture", &bot, desired, "new-key", &held, None)
            .await,
        Ok(()),
    );
    let provider = provider.lock().unwrap();
    assert_eq!(
        provider.puts,
        [(
            "retained-route".into(),
            json!({"agent_api_key_id":"new-key"})
        )]
    );
    assert_eq!(provider.routes[0], decoy);
    task.abort();
}

#[tokio::test]
async fn key_revocation_refuses_a_reference_on_an_inactive_route() {
    let (client, provider, task) = serve().await;
    let mut bot = bot();
    bot.request.external_bot_id = "bot-fixture".into();
    provider.lock().unwrap().keys = vec![json!({
        "id":"held-key", "name":"cma:bot:bot_fixture:route:1", "is_active":true,
        "scopes":"proxy read", "allowed_service_ids":[], "allowed_node_ids":[],
        "allow_all_services":false, "allow_all_nodes":false,
        "credential_source":{"type":"personal"}, "platform":"generic",
        "purpose":"general", "scheduled_write_enabled":false
    })];
    let decoy = route("matching-bot", "bot-fixture", "held-key-other");
    provider.lock().unwrap().routes =
        vec![decoy.clone(), route("other-route", "other-bot", "held-key")];
    assert_eq!(
        client.revoke_key("fixture", &bot, "held-key", None).await,
        Err(BotError::Forbidden)
    );
    assert!(provider.lock().unwrap().deletes.is_empty());
    provider.lock().unwrap().routes = vec![decoy];
    assert_eq!(
        client.revoke_key("fixture", &bot, "held-key", None).await,
        Ok(BotRemovalOutcome::Complete)
    );
    assert_eq!(provider.lock().unwrap().deletes, ["held-key"]);
    task.abort();
}

#[tokio::test]
async fn callback_requires_exact_key_and_url_readback() {
    let (client, provider, task) = serve().await;
    let bot = bot();
    let id = "held-key";
    let url = "https://gateway.example/v1/callbacks/channel-fixture";
    let key = json!({
        "id":id, "name":"cma:bot:bot_fixture:route:1", "is_active":true,
        "scopes":"proxy read", "allowed_service_ids":[], "allowed_node_ids":[],
        "allow_all_services":false, "allow_all_nodes":false,
        "credential_source":{"type":"personal"}, "platform":"generic",
        "purpose":"general", "scheduled_write_enabled":false
    });
    let mut inactive = key.clone();
    inactive["is_active"] = false.into();
    provider.lock().unwrap().keys = vec![inactive];
    assert_eq!(
        client.callback("fixture", &bot, id, url, None).await,
        Err(BotError::Forbidden),
    );
    assert!(provider.lock().unwrap().callbacks.is_empty());
    provider.lock().unwrap().keys = vec![key.clone()];
    let mut exact = key;
    exact["callback_url"] = url.into();
    for (field, observed, expected) in [
        ("id", json!("other-key"), Err(BotError::Unavailable)),
        ("callback_url", Value::Null, Err(BotError::Unavailable)),
        (
            "callback_url",
            json!("https://gateway.example/v1/callbacks/other"),
            Err(BotError::Unavailable),
        ),
        (
            "name",
            json!("cma:bot:other:route:1"),
            Err(BotError::Forbidden),
        ),
    ] {
        let mut reply = exact.clone();
        reply[field] = observed;
        provider.lock().unwrap().callback_reply = reply;
        assert_eq!(
            client.callback("fixture", &bot, id, url, None).await,
            expected,
            "{field}"
        );
    }
    provider.lock().unwrap().callback_reply = exact;
    assert_eq!(
        client.callback("fixture", &bot, id, url, None).await,
        Ok(())
    );
    assert_eq!(
        provider.lock().unwrap().callbacks,
        vec![("held-key".into(), json!({"callback_url":url})); 5]
    );
    task.abort();
}

#[test]
fn removal_inventory_binds_exact_owner_and_target() {
    use cma_gateway::removal_inventory::{
        removal_decision, InventoryOwner, RemovalDecision, RemovalInventory,
    };
    let expected = || InventoryOwner::Organization("owner");
    let confirm = |scope, total, ids| {
        removal_decision(
            Some(404),
            expected(),
            "target",
            Some(RemovalInventory {
                owner: scope,
                total,
                ids,
            }),
        )
    };
    assert_eq!(
        confirm(expected(), 1, &["target-other"]),
        RemovalDecision::Complete
    );
    assert_eq!(
        confirm(expected(), 1, &["target"]),
        RemovalDecision::Pending
    );
    assert_eq!(
        confirm(expected(), 2, &["target-other"]),
        RemovalDecision::Pending
    );
    assert_eq!(
        confirm(expected(), 2, &["other", "other"]),
        RemovalDecision::Pending
    );
    assert_eq!(
        confirm(InventoryOwner::Organization("other-owner"), 0, &[]),
        RemovalDecision::Pending
    );
    assert_eq!(
        confirm(InventoryOwner::Person("owner"), 0, &[]),
        RemovalDecision::Pending
    );
    assert_eq!(
        removal_decision(Some(404), expected(), "target", None),
        RemovalDecision::Pending
    );
    assert_eq!(
        removal_decision(Some(204), expected(), "target", None),
        RemovalDecision::Complete
    );
    assert_eq!(
        removal_decision(Some(503), expected(), "target", None),
        RemovalDecision::Unanswered
    );
    for (owner, result) in [
        (expected(), RemovalDecision::Complete),
        (
            InventoryOwner::Organization("another-owner"),
            RemovalDecision::Pending,
        ),
    ] {
        assert_eq!(
            removal_decision(
                None,
                expected(),
                "target",
                Some(RemovalInventory {
                    owner,
                    total: 0,
                    ids: &[]
                }),
            ),
            result
        );
    }
}
