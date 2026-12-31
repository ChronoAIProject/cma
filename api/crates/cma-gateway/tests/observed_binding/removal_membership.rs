use super::{bot, route};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::get,
    Json, Router,
};
use cma_gateway::gateway::nyxid::NyxidClient;
use layer2_core::bots::{BotRemoval, BotRemovalOutcome};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct OrgRemoval {
    rows: Mutex<OrgRemovalRows>,
    delete_entered: tokio::sync::Notify,
    delete_released: tokio::sync::Notify,
}

#[derive(Default)]
struct OrgRemovalRows {
    a_is_admin: bool,
    pause_delete: bool,
    key: Option<Value>,
    route: Option<Value>,
    route_total: Option<u64>,
    events: Vec<(&'static str, &'static str)>,
}

fn actor(headers: &axum::http::HeaderMap) -> &'static str {
    match headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|key| key.to_str().ok())
    {
        Some("Bearer admin-a") => "a",
        Some("Bearer admin-b") => "b",
        _ => panic!("fixture requires an administrator credential"),
    }
}

async fn change_admin(
    State(state): State<Arc<OrgRemoval>>,
    headers: axum::http::HeaderMap,
    Json(enabled): Json<bool>,
) -> StatusCode {
    assert_eq!(actor(&headers), "b");
    let mut rows = state.rows.lock().unwrap();
    rows.events.push(("b", "change_admin"));
    rows.a_is_admin = enabled;
    StatusCode::NO_CONTENT
}

fn removal_routes(state: Arc<OrgRemoval>) -> Router {
    use axum::{extract::Query, http::HeaderMap, response::IntoResponse, routing::put};
    use std::collections::HashMap;

    let keys = get(
        |State(state): State<Arc<OrgRemoval>>,
         headers: HeaderMap,
         Query(query): Query<HashMap<String, String>>| async move {
            assert_eq!(query.get("org_id").map(String::as_str), Some("org-fixture"));
            let mut rows = state.rows.lock().unwrap();
            let who = actor(&headers);
            rows.events.push((who, "keys"));
            if who == "a" && !rows.a_is_admin {
                return StatusCode::FORBIDDEN.into_response();
            }
            Json(json!({"keys": rows.key.iter().collect::<Vec<_>>()})).into_response()
        },
    );
    let routes = get(
        |State(state): State<Arc<OrgRemoval>>,
         headers: HeaderMap,
         Query(query): Query<HashMap<String, String>>| async move {
            assert_eq!(query.get("org_id").map(String::as_str), Some("org-fixture"));
            let mut rows = state.rows.lock().unwrap();
            let who = actor(&headers);
            rows.events.push((who, "routes"));
            if who == "a" && !rows.a_is_admin {
                return StatusCode::FORBIDDEN.into_response();
            }
            Json(json!({"total": rows.route_total.unwrap_or_else(|| u64::from(rows.route.is_some())), "conversations": rows.route.iter().collect::<Vec<_>>()})).into_response()
        },
    );
    Router::new()
        .route("/fixture/admin-a", put(change_admin))
        .route("/api/v1/api-keys", keys)
        .route("/api/v1/channel-conversations", routes)
        .route(
            "/api/v1/api-keys/{id}",
            get(
                |State(state): State<Arc<OrgRemoval>>,
                 headers: HeaderMap,
                 Path(id): Path<String>| async move {
                    let mut rows = state.rows.lock().unwrap();
                    let who = actor(&headers);
                    rows.events.push((who, "key"));
                    if who == "a" && !rows.a_is_admin {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    rows.key.clone().filter(|key| key["id"] == id).map_or_else(
                        || StatusCode::NOT_FOUND.into_response(),
                        |key| Json(key).into_response(),
                    )
                },
            )
            .delete(
                |State(state): State<Arc<OrgRemoval>>,
                 headers: HeaderMap,
                 Path(id): Path<String>| async move {
                    assert_eq!(id, "held-key");
                    perform_removal(state, actor(&headers), false).await
                },
            ),
        )
        .route(
            "/api/v1/channel-conversations/{id}",
            axum::routing::delete(
                |State(state): State<Arc<OrgRemoval>>,
                 headers: HeaderMap,
                 Path(id): Path<String>| async move {
                    assert_eq!(id, "held-route");
                    perform_removal(state, actor(&headers), true).await
                },
            ),
        )
        .with_state(state)
}

async fn perform_removal(state: Arc<OrgRemoval>, who: &'static str, route: bool) -> StatusCode {
    let pause = {
        let mut rows = state.rows.lock().unwrap();
        rows.events.push((who, "delete"));
        std::mem::take(&mut rows.pause_delete)
    };
    if pause {
        assert_eq!(who, "a");
        state.delete_entered.notify_one();
        state.delete_released.notified().await;
    }
    let mut rows = state.rows.lock().unwrap();
    if who == "a" && !rows.a_is_admin {
        return StatusCode::NOT_FOUND;
    }
    if route {
        rows.route = None;
    } else {
        rows.key = None;
    }
    StatusCode::NO_CONTENT
}

async fn removal_after_admin_change(route_removal: bool) {
    use layer2_core::{
        bots::BotOwnership,
        resource_access::{ResourceActor, ResourceOwner},
        SubjectId,
    };

    let state = Arc::new(OrgRemoval::default());
    let mut bot = bot();
    bot.owner = SubjectId::new("org-fixture");
    bot.request.external_bot_id = "bot-fixture".into();
    let admin = SubjectId::new("admin-a");
    bot.ownership = Some(BotOwnership {
        owner: ResourceOwner::Organization {
            subject: bot.owner.clone(),
        },
        created_by: ResourceActor::Human {
            subject: admin.clone(),
        },
        credential_subject: admin,
        credential_incarnation: None,
        authorization_grant_id: None,
    });
    let target = if route_removal {
        let mut row = route("held-route", "bot-fixture", "held-key");
        row["is_active"] = true.into();
        state.rows.lock().unwrap().route = Some(row);
        BotRemoval::Route {
            id: "held-route".into(),
            key: "held-key".into(),
        }
    } else {
        state.rows.lock().unwrap().key = Some(json!({
            "id":"held-key", "name":"cma:bot:bot_fixture:route:1", "is_active":true,
            "scopes":"proxy read", "allowed_service_ids":[], "allowed_node_ids":[],
            "allow_all_services":false, "allow_all_nodes":false,
            "credential_source":{"type":"org", "org_id":"org-fixture", "allowed":true},
            "platform":"generic", "purpose":"general", "scheduled_write_enabled":false
        }));
        BotRemoval::Key {
            id: "held-key".into(),
        }
    };
    {
        let mut rows = state.rows.lock().unwrap();
        rows.a_is_admin = true;
        rows.pause_delete = true;
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = NyxidClient {
        http: reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .retry(reqwest::retry::never())
            .build()
            .unwrap(),
        base: format!("http://{}", listener.local_addr().unwrap()),
    };
    let server = tokio::spawn({
        let router = removal_routes(state.clone());
        async move { axum::serve(listener, router).await.unwrap() }
    });
    let admin_client = &client;
    let change_admin = |enabled: bool| async move {
        let response = admin_client
            .http
            .put(format!("{}/fixture/admin-a", admin_client.base))
            .bearer_auth("admin-b")
            .json(&enabled)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    };
    let held = ["held-key".to_owned()];
    let (outcome, ()) = tokio::join!(
        async {
            if route_removal {
                client.delete_routes("admin-a", &bot, &held, None).await
            } else {
                client.revoke_key("admin-a", &bot, "held-key", None).await
            }
        },
        async {
            tokio::time::timeout(
                std::time::Duration::from_secs(10),
                state.delete_entered.notified(),
            )
            .await
            .unwrap();
            change_admin(false).await;
            state.delete_released.notify_one();
        },
    );
    assert_eq!(outcome, Ok(BotRemovalOutcome::Pending(target.clone())));
    assert!(client
        .confirm_removal("admin-a", &bot, &target, None)
        .await
        .is_err());

    let (path, items, expected_id) = if route_removal {
        ("channel-conversations", "conversations", "held-route")
    } else {
        ("api-keys", "keys", "held-key")
    };
    let observed: Value = client
        .http
        .get(format!("{}/api/v1/{path}?org_id=org-fixture", client.base))
        .bearer_auth("admin-b")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(observed[items][0]["id"], expected_id);
    assert_eq!(
        client.retry_removal("admin-a", &bot, &target, None).await,
        Ok(BotRemovalOutcome::Pending(target.clone()))
    );
    assert_eq!(
        state
            .rows
            .lock()
            .unwrap()
            .events
            .iter()
            .filter(|event| **event == ("a", "delete"))
            .count(),
        1
    );

    if route_removal {
        let response = client
            .http
            .delete(format!("{}/api/v1/{path}/{expected_id}", client.base))
            .bearer_auth("admin-b")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }
    change_admin(true).await;
    if route_removal {
        state.rows.lock().unwrap().route_total = Some(1);
        assert!(client
            .confirm_removal("admin-a", &bot, &target, None)
            .await
            .is_err());
        assert_eq!(
            client.retry_removal("admin-a", &bot, &target, None).await,
            Ok(BotRemovalOutcome::Pending(target.clone()))
        );
        state.rows.lock().unwrap().route_total = None;
    } else {
        const NAME: &str = "cma:bot:bot_fixture:route:1";
        state.rows.lock().unwrap().key.as_mut().unwrap()["name"] =
            "outside-fixture-namespace".into();
        assert_eq!(
            client.confirm_removal("admin-a", &bot, &target, None).await,
            Ok(false)
        );
        assert_eq!(
            client.retry_removal("admin-a", &bot, &target, None).await,
            Ok(BotRemovalOutcome::Pending(target.clone()))
        );
        state.rows.lock().unwrap().key.as_mut().unwrap()["name"] = NAME.into();
    }
    assert_eq!(
        client.retry_removal("admin-a", &bot, &target, None).await,
        Ok(BotRemovalOutcome::Complete)
    );
    let rows = state.rows.lock().unwrap();
    assert!(rows.key.is_none() && rows.route.is_none());
    assert_eq!(
        rows.events
            .iter()
            .filter(|event| **event == ("a", "delete"))
            .count(),
        if route_removal { 1 } else { 2 }
    );
    server.abort();
}

#[tokio::test]
async fn key_removal_rechecks_the_same_owner_after_membership_changes() {
    removal_after_admin_change(false).await;
}

#[tokio::test]
async fn route_removal_rechecks_the_same_owner_after_membership_changes() {
    removal_after_admin_change(true).await;
}
