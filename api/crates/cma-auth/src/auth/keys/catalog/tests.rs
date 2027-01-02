use super::*;
use axum::{http::StatusCode, response::IntoResponse, routing::get, Json, Router};
use serde_json::json;
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn only_the_first_unresolved_alias_loads_the_catalog() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let fail = Arc::new(Mutex::new(None));
    let mut app = Router::new();
    for path in [super::super::USER_SERVICES_PATH, SERVICES_PATH] {
        let log = calls.clone();
        let fail = fail.clone();
        app = app.route(path, get(move || {
            let log = log.clone();
            let fail = fail.clone();
            async move {
                log.lock().unwrap().push(path);
                if *fail.lock().unwrap() == Some(path) {
                    return StatusCode::SERVICE_UNAVAILABLE.into_response();
                }
                if path == SERVICES_PATH {
                    return Json(json!([
                        {"slug":"alpha","id":"a","is_active":true},
                        {"slug":"beta","id":"b","is_active":true},
                        {"slug":"blocked","id":"c","is_active":true}
                    ])).into_response();
                }
                let personal = json!({"type":"personal"});
                Json(json!([
                    {"slug":"mine","id":"one","catalog_service_slug":"alpha","catalog_service_id":"a","is_active":true,"credential_source":personal},
                    {"slug":"theirs","id":"two","catalog_service_slug":"beta","catalog_service_id":"b","is_active":true,"credential_source":personal},
                    {"slug":"other","id":"three","catalog_service_slug":"blocked","catalog_service_id":"c","is_active":true,"credential_source":personal},
                    {"slug":"blocked","id":"old","is_active":false,"credential_source":personal},
                    {"slug":"org","id":"restricted","is_active":true,"credential_source":{"type":"org"}}
                ])).into_response()
            }
        }));
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let issuer = KeyIssuer::new(reqwest::Client::new(), base, "fixture");
    let user = super::super::USER_SERVICES_PATH;
    let reads = || std::mem::take(&mut *calls.lock().unwrap());
    let ids = |names: &[&str]| {
        names
            .iter()
            .map(|name| ServiceId::new(*name))
            .collect::<Vec<_>>()
    };
    let select = |names: Vec<ServiceId>| {
        let issuer = &issuer;
        async move { issuer.consent_connections("fixture", &names).await }
    };
    assert!(matches!(
        select(vec![]).await,
        Err(KeyIssuerError::EmptyGrant)
    ));
    assert_eq!(reads(), [user]);
    assert_eq!(
        select(ids(&["one", "mine"])).await.unwrap(),
        [("one".into(), Some("mine".into()))]
    );
    assert_eq!(reads(), [user]);
    for first in ["blocked", "absent", "org"] {
        assert!(matches!(select(ids(&["mine", first, "alpha"])).await,
            Err(KeyIssuerError::ServiceNotGranted(id)) if id.as_str() == first));
        assert_eq!(reads(), [user]);
    }
    assert!(issuer
        .resolves_all("fixture", &ids(&["org"]))
        .await
        .unwrap());
    assert_eq!(reads(), [user]);
    assert_eq!(
        select(ids(&["alpha", "mine", "beta", "alpha"]))
            .await
            .unwrap(),
        [
            ("one".into(), Some("alpha".into())),
            ("two".into(), Some("beta".into()))
        ]
    );
    assert_eq!(reads(), [user, SERVICES_PATH]);
    assert!(matches!(select(ids(&["alpha","absent","beta"])).await,
        Err(KeyIssuerError::ServiceNotGranted(id)) if id.as_str() == "absent"));
    assert_eq!(reads(), [user, SERVICES_PATH]);
    for path in [user, SERVICES_PATH] {
        *fail.lock().unwrap() = Some(path);
        assert!(matches!(
            select(ids(&["alpha", "absent"])).await,
            Err(KeyIssuerError::Refused(503))
        ));
        assert_eq!(
            reads(),
            if path == user {
                vec![user]
            } else {
                vec![user, SERVICES_PATH]
            }
        );
    }
    server.abort();
}
