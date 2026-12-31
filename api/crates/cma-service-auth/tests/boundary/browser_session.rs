use axum::{http::header, routing::post, Json, Router};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use cma_service_auth::{browser::BrowserAuth, AuthError, NyxIdAuth, Service};
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, Document},
    options::ClientOptions,
    Client, Database,
};
use ring::{aead, digest};
use serde_json::json;
use std::{collections::VecDeque, io, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, Mutex},
    task::{JoinHandle, JoinSet},
};

const ORIGIN: &str = "https://browser.example.test";
const HANDLE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const COOKIE: &str = "__Host-cma-event-gateway";
const KEY: [u8; 32] = [0; 32];

fn identity(issuer: &str) -> NyxIdAuth {
    NyxIdAuth::new(
        issuer,
        Service::EventGateway,
        "fixture-client",
        "fixture-placeholder".into(),
    )
    .unwrap()
}

fn browser(db: &Database, issuer: &str) -> BrowserAuth {
    BrowserAuth::new(
        identity(issuer),
        db,
        "eg_auth_sessions",
        ORIGIN,
        "/api/event-gateway",
        "/event-gateway",
        &KEY,
    )
    .unwrap()
}

async fn serve(router: Router) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (url, server)
}

async fn fixture_database(address: SocketAddr) -> Database {
    let mut options = ClientOptions::parse(format!("mongodb://{address}/?directConnection=true"))
        .await
        .unwrap();
    options.server_selection_timeout = Some(Duration::from_secs(2));
    Client::with_options(options)
        .unwrap()
        .database("browser_fixture")
}

#[tokio::test]
async fn browser_configuration_requires_the_exact_session_location() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let db = fixture_database(listener.local_addr().unwrap()).await;
    assert!(BrowserAuth::new(
        identity(ORIGIN),
        &db,
        "eg_auth_sessions",
        ORIGIN,
        "/api/event-gateway",
        "/event-gateway",
        &KEY
    )
    .is_ok());
    for (origin, collection, prefix, landing) in [
        (
            "http://browser.example.test",
            "eg_auth_sessions",
            "/api/event-gateway",
            "/event-gateway",
        ),
        (
            "https://browser.example.test/",
            "eg_auth_sessions",
            "/api/event-gateway",
            "/event-gateway",
        ),
        (ORIGIN, "other", "/api/event-gateway", "/event-gateway"),
        (ORIGIN, "eg_auth_sessions", "/api/other", "/event-gateway"),
        (ORIGIN, "eg_auth_sessions", "/api/event-gateway", "/other"),
    ] {
        assert!(matches!(
            BrowserAuth::new(
                identity(ORIGIN),
                &db,
                collection,
                origin,
                prefix,
                landing,
                &KEY
            ),
            Err(AuthError::Configuration)
        ));
    }
    assert!(matches!(
        BrowserAuth::new(
            identity(ORIGIN),
            &db,
            "eg_auth_sessions",
            ORIGIN,
            "/api/event-gateway",
            "/event-gateway",
            &[0; 31]
        ),
        Err(AuthError::Configuration)
    ));
}

#[tokio::test]
async fn browser_migration_requires_collection_before_exact_expiry_index() {
    use mongodb::{options::IndexOptions, IndexModel};

    const COLLECTION: &str = "fixture_browser_sessions";
    let validator = doc! {
        "$jsonSchema": {
            "bsonType": "object",
            "additionalProperties": false,
            "required": ["_id", "kind", "payload", "expires_at"],
            "properties": {
                "_id": {"bsonType": "string"},
                "kind": {"enum": ["transaction", "session"]},
                "payload": {"bsonType": "binData"},
                "expires_at": {"bsonType": "date"},
            },
        },
    };
    let (db, mut commands, peer) = recording_db([doc! {"ok": 1}, doc! {"ok": 1}]).await;
    cma_service_auth::browser::migrate(&db, COLLECTION).await.unwrap();
    let create = commands.try_recv().expect("collection creation");
    assert_eq!(create.get_str("create").unwrap(), COLLECTION);
    assert_eq!(create.get_document("validator").unwrap(), &validator);
    assert_eq!(create.get_str("validationLevel").unwrap(), "strict");
    assert_eq!(create.get_str("validationAction").unwrap(), "error");
    let add_index = commands.try_recv().expect("expiry index after creation");
    assert_eq!(add_index.get_str("createIndexes").unwrap(), COLLECTION);
    let models = add_index.get_array("indexes").unwrap();
    assert_eq!(models.len(), 1);
    let expiry = models[0].as_document().unwrap();
    assert_eq!(expiry.get_document("key").unwrap(), &doc! {"expires_at": 1});
    assert_eq!(expiry.get_str("name").unwrap(), "expires_at_1");
    assert!(matches!(
        expiry.get("expireAfterSeconds"),
        Some(mongodb::bson::Bson::Int32(0) | mongodb::bson::Bson::Int64(0))
    ));

    let expected = cma_service_migrations::describe(async {
        cma_service_migrations::collection(&db, COLLECTION, validator, true)
            .await
            .map_err(|_| "literal browser collection")?;
        cma_service_migrations::indexes(
            &db,
            COLLECTION,
            vec![IndexModel::builder()
                .keys(doc! {"expires_at": 1})
                .options(IndexOptions::builder().expire_after(Duration::ZERO).build())
                .build()],
        )
        .await
        .map_err(|_| "literal browser expiry index")
    })
    .await
    .unwrap();
    let actual = cma_service_migrations::describe(async {
        cma_service_auth::browser::migrate(&db, COLLECTION)
            .await
            .map_err(|_| "browser migration description")
    })
    .await
    .unwrap();
    assert_eq!(actual, expected);
    assert!(commands.try_recv().is_err());
    peer.abort();

    let (db, mut commands, peer) =
        recording_db([doc! {"ok": 0, "code": 2, "errmsg": "fixture create refusal"}]).await;
    assert!(cma_service_auth::browser::migrate(&db, COLLECTION).await.is_err());
    assert_eq!(
        commands.try_recv().unwrap().get_str("create").unwrap(),
        COLLECTION
    );
    assert!(commands.try_recv().is_err());
    peer.abort();
}

#[tokio::test]
async fn browser_routes_bind_only_the_expected_methods() {
    use reqwest::Method;

    let (db, mut commands, peer) = recording_db([]).await;
    let (url, server) = serve(Arc::new(browser(&db, ORIGIN)).routes()).await;
    let client = reqwest::Client::new();
    for (method, path, status) in [
        (Method::GET, "/auth/login", 403),
        (Method::HEAD, "/auth/login", 403),
        (Method::POST, "/auth/login", 405),
        (Method::GET, "/auth/callback?code=&state=", 401),
        (Method::POST, "/auth/callback", 405),
        (Method::GET, "/auth/session", 401),
        (Method::POST, "/auth/session", 405),
        (Method::POST, "/auth/logout", 403),
        (Method::GET, "/auth/logout", 405),
        (Method::HEAD, "/auth/logout", 405),
    ] {
        let response = client
            .request(method.clone(), format!("{url}{path}"))
            .header("sec-fetch-site", "cross-site")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), status, "{method} {path}");
    }
    assert!(commands.try_recv().is_err());
    server.abort();
    peer.abort();
}

#[tokio::test]
async fn browser_middleware_requires_origin_before_using_a_cookie() {
    let (db, mut commands, peer) =
        recording_db([empty_find(), empty_find(), empty_find(), empty_find()]).await;
    let auth = Arc::new(browser(&db, ORIGIN));
    let routes = auth.protect(
        Router::new()
            .route("/protected", axum::routing::any(|| async { "ok" }))
            .route("/auth/anything", axum::routing::any(|| async { "ok" }))
            .route("/auth", axum::routing::any(|| async { "ok" }))
            .route("/healthz", axum::routing::any(|| async { "ok" }))
            .route("/readyz", axum::routing::any(|| async { "ok" }))
            .route("/healthz/extra", axum::routing::any(|| async { "ok" })),
    );
    let (url, server) = serve(routes).await;
    let client = reqwest::Client::new();
    for (method, path, origin, expected, reads) in [
        (reqwest::Method::POST, "/protected", None, 403, false),
        (
            reqwest::Method::POST,
            "/protected",
            Some("https://wrong.example.test"),
            403,
            false,
        ),
        (reqwest::Method::POST, "/auth/anything", None, 200, false),
        (reqwest::Method::POST, "/healthz", None, 200, false),
        (reqwest::Method::POST, "/readyz", None, 200, false),
        (reqwest::Method::POST, "/auth", None, 403, false),
        (reqwest::Method::POST, "/healthz/extra", None, 403, false),
        (reqwest::Method::GET, "/protected", None, 401, true),
        (reqwest::Method::HEAD, "/protected", None, 401, true),
        (reqwest::Method::OPTIONS, "/protected", None, 401, true),
        (reqwest::Method::POST, "/protected", Some(ORIGIN), 401, true),
    ] {
        let mut request = client
            .request(method, format!("{url}{path}"))
            .header(header::COOKIE, format!("{COOKIE}={HANDLE}"));
        if let Some(origin) = origin {
            request = request.header(header::ORIGIN, origin);
        }
        assert_eq!(
            request.send().await.unwrap().status().as_u16(),
            expected,
            "{path}"
        );
        if reads {
            let command = commands.try_recv().expect("session read");
            assert_eq!(command.get_str("find").unwrap(), "eg_auth_sessions");
            assert_eq!(
                command
                    .get_document("filter")
                    .unwrap()
                    .get_str("kind")
                    .unwrap(),
                "session"
            );
        }
        assert!(commands.try_recv().is_err());
    }
    let response = client
        .post(format!("{url}/protected"))
        .header(
            header::COOKIE,
            format!("{COOKIE}={HANDLE}; {COOKIE}={HANDLE}"),
        )
        .header(header::AUTHORIZATION, "Bearer fixture-header")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    assert!(commands.try_recv().is_err());
    server.abort();
    peer.abort();
}

#[tokio::test]
async fn browser_login_refuses_cross_site_before_opening_a_transaction() {
    let (db, mut commands, peer) = recording_db([doc! {"ok": 1, "n": 1}]).await;
    let (url, server) = serve(Arc::new(browser(&db, ORIGIN)).routes()).await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let response = client
        .get(format!("{url}/auth/login"))
        .header("sec-fetch-site", "cross-site")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 403);
    assert!(commands.try_recv().is_err());
    let response = client
        .get(format!("{url}/auth/login"))
        .header("sec-fetch-site", "Cross-Site")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 303);
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.starts_with(&format!("{COOKIE}-login=")));
    assert!(cookie.ends_with("; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=300"));
    assert_eq!(
        commands.try_recv().unwrap().get_str("insert").unwrap(),
        "eg_auth_sessions"
    );
    assert!(commands.try_recv().is_err());
    server.abort();
    peer.abort();
}

#[tokio::test]
async fn browser_callback_refuses_invalid_code_or_state_before_consuming() {
    let (db, mut commands, peer) =
        recording_db([doc! {"ok": 1, "value": null}, doc! {"ok": 1, "value": null}]).await;
    let (url, server) = serve(Arc::new(browser(&db, ORIGIN)).routes()).await;
    let client = reqwest::Client::new();
    for (code, state, cookie, consumes) in [
        (String::new(), HANDLE, HANDLE, false),
        ("x".repeat(4097), HANDLE, HANDLE, false),
        ("x".into(), "other", HANDLE, false),
        ("x".into(), HANDLE, "short", false),
        ("x".into(), HANDLE, HANDLE, true),
        ("x".repeat(4096), HANDLE, HANDLE, true),
    ] {
        let response = client
            .get(format!("{url}/auth/callback"))
            .query(&[("code", code.as_str()), ("state", state)])
            .header(header::COOKIE, format!("{COOKIE}-login={cookie}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 401);
        if consumes {
            let command = commands
                .try_recv()
                .expect("matching callback consumes once");
            assert_eq!(
                command.get_str("findAndModify").unwrap(),
                "eg_auth_sessions"
            );
            assert!(command.get_bool("remove").unwrap());
            assert_eq!(
                command
                    .get_document("query")
                    .unwrap()
                    .get_str("kind")
                    .unwrap(),
                "transaction"
            );
        }
        assert!(commands.try_recv().is_err());
    }
    server.abort();
    peer.abort();
}

#[tokio::test]
async fn browser_session_rejects_short_payload_before_opening() {
    let (db, mut commands, peer) = recording_db([
        find_row(payload(vec![0; 27])),
        find_row(payload(vec![0; 28])),
    ])
    .await;
    let (url, server) = serve(Arc::new(browser(&db, ORIGIN)).routes()).await;
    let client = reqwest::Client::new();
    for expected in [503, 401] {
        let response = client
            .get(format!("{url}/auth/session"))
            .header(header::COOKIE, format!("{COOKIE}={HANDLE}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), expected);
        assert_eq!(
            commands.try_recv().unwrap().get_str("find").unwrap(),
            "eg_auth_sessions"
        );
        assert!(commands.try_recv().is_err());
    }
    server.abort();
    peer.abort();
}

#[tokio::test]
async fn browser_callback_checks_token_response_before_creating_a_session() {
    const PREVIOUS: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let valid = json!({"token_type":"BeArEr", "access_token":"token"}).to_string();
    let oversized_body = format!("{valid}{}", " ".repeat(65537 - valid.len()));
    let exact_body = format!("{valid}{}", " ".repeat(65536 - valid.len()));
    let responses = [
        (
            200,
            json!({"token_type":"wrong", "access_token":"token"}).to_string(),
            401,
            false,
        ),
        (
            200,
            json!({"token_type":"bearer", "access_token":"x".repeat(16385)}).to_string(),
            401,
            false,
        ),
        (200, oversized_body, 503, false),
        (300, valid, 503, false),
        (299, exact_body, 303, true),
    ];
    for (status, body, expected, saves) in responses {
        let introspection = Arc::new(Mutex::new(0));
        let observed = introspection.clone();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let fixture_issuer = issuer.clone();
        let routes = Router::new()
            .route("/oauth/token", post(move || { let body = body.clone(); async move {
                (axum::http::StatusCode::from_u16(status).unwrap(), body)
            }}))
            .route("/oauth/introspect", post(move || { let observed = observed.clone(); let issuer = fixture_issuer.clone(); async move {
                *observed.lock().await += 1;
                Json(json!({"active":true,"sub":"fixture-subject","iss":issuer,"exp":u64::MAX,"token_type":"access","permissions":["fixture:read"]}))
            }}));
        let idp = tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let transaction = encrypted_transaction();
        let mut replies = vec![doc! {"ok": 1, "value": transaction}];
        if saves {
            replies.push(doc! {"ok": 1, "n": 1});
            replies.push(doc! {"ok": 1, "n": 1});
        }
        let (db, mut commands, peer) = recording_db(replies).await;
        let (url, server) = serve(Arc::new(browser(&db, &issuer)).routes()).await;
        let response = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
            .get(format!("{url}/auth/callback"))
            .query(&[("code", "code"), ("state", HANDLE)])
            .header(
                header::COOKIE,
                format!("{COOKIE}-login={HANDLE}; {COOKIE}={PREVIOUS}"),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), expected);
        assert_eq!(
            commands
                .try_recv()
                .unwrap()
                .get_str("findAndModify")
                .unwrap(),
            "eg_auth_sessions"
        );
        if saves {
            let revoke = commands.try_recv().unwrap();
            assert_eq!(revoke.get_str("delete").unwrap(), "eg_auth_sessions");
            let delete = revoke.get_array("deletes").unwrap()[0]
                .as_document()
                .unwrap();
            assert_eq!(
                delete.get_document("q").unwrap(),
                &doc! {
                    "_id": URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, PREVIOUS.as_bytes())),
                    "kind": "session",
                }
            );
            let cookies: Vec<_> = response
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .map(|value| value.to_str().unwrap())
                .collect();
            assert_eq!(cookies.len(), 2);
            assert!(cookies[0].starts_with(&format!("{COOKIE}=")));
            assert!(cookies[0].ends_with("Max-Age=3600"));
            assert_eq!(
                cookies[1],
                format!("{COOKIE}-login=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0")
            );
            assert_eq!(
                commands.try_recv().unwrap().get_str("insert").unwrap(),
                "eg_auth_sessions"
            );
        }
        assert_eq!(*introspection.lock().await, usize::from(saves));
        assert!(commands.try_recv().is_err());
        server.abort();
        idp.abort();
        peer.abort();
    }
}

#[tokio::test]
async fn browser_login_stores_the_issued_handle_for_five_minutes() {
    use mongodb::bson::DateTime;

    let (db, mut commands, peer) = recording_db([doc! {"ok": 1, "n": 1}]).await;
    let (url, server) = serve(Arc::new(browser(&db, ORIGIN)).routes()).await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    let before = DateTime::now().timestamp_millis();
    let response = client
        .get(format!("{url}/auth/login"))
        .send()
        .await
        .unwrap();
    let after = DateTime::now().timestamp_millis();
    assert_eq!(response.status().as_u16(), 303);
    let cookie = response.headers()[header::SET_COOKIE].to_str().unwrap();
    let handle = cookie
        .strip_prefix(&format!("{COOKIE}-login="))
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    assert_eq!(handle.len(), 43);
    assert!(cookie.ends_with("Max-Age=300"));

    let command = commands.try_recv().expect("login transaction insert");
    assert_eq!(command.get_str("insert").unwrap(), "eg_auth_sessions");
    let records = command.get_array("documents").unwrap();
    assert_eq!(records.len(), 1);
    let row = records[0].as_document().unwrap();
    assert_eq!(
        row.get_str("_id").unwrap(),
        URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, handle.as_bytes()))
    );
    assert_eq!(row.get_str("kind").unwrap(), "transaction");
    let expiry = row.get_datetime("expires_at").unwrap().timestamp_millis();
    assert!((before + 300_000..=after + 300_000).contains(&expiry));
    assert!(commands.try_recv().is_err());
    server.abort();
    peer.abort();
}

#[tokio::test]
async fn browser_login_issues_distinct_canonical_handles_and_challenges() {
    let (db, mut commands, peer) =
        recording_db([doc! {"ok": 1, "n": 1}, doc! {"ok": 1, "n": 1}]).await;
    let (url, server) = serve(Arc::new(browser(&db, ORIGIN)).routes()).await;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let mut issued = Vec::new();
    for _ in 0..2 {
        let response = client
            .get(format!("{url}/auth/login"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 303);
        let redirect =
            url::Url::parse(response.headers()[header::LOCATION].to_str().unwrap()).unwrap();
        let fields: std::collections::BTreeMap<_, _> = redirect.query_pairs().collect();
        let handle = &fields["state"];
        let challenge = &fields["code_challenge"];
        assert_eq!(fields["code_challenge_method"], "S256");
        for text in [handle, challenge] {
            let bytes = URL_SAFE_NO_PAD.decode(text.as_bytes()).unwrap();
            assert_eq!(bytes.len(), 32);
            assert_eq!(URL_SAFE_NO_PAD.encode(bytes), text.as_ref());
        }
        assert!(response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .starts_with(&format!("{COOKIE}-login={handle};")));
        let command = commands.try_recv().expect("one login transaction insert");
        let rows = command.get_array("documents").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].as_document().unwrap().get_str("_id").unwrap(),
            URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, handle.as_bytes()))
        );
        issued.push((handle.to_string(), challenge.to_string()));
    }
    assert_ne!(issued[0].0, issued[1].0);
    assert_ne!(issued[0].1, issued[1].1);
    assert!(commands.try_recv().is_err());
    server.abort();
    peer.abort();
}

#[tokio::test]
async fn browser_logout_deletes_only_the_selected_session_before_clearing() {
    let (db, mut commands, peer) = recording_db([
        doc! {"ok": 0, "code": 2, "errmsg": "fixture refusal"},
        doc! {"ok": 1, "n": 0},
    ])
    .await;
    let (url, server) = serve(Arc::new(browser(&db, ORIGIN)).routes()).await;
    let client = reqwest::Client::new();

    let refused = client
        .post(format!("{url}/auth/logout"))
        .header(header::ORIGIN, "https://other.example.test")
        .header(header::COOKIE, format!("{COOKIE}={HANDLE}"))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status().as_u16(), 403);
    assert!(!refused.headers().contains_key(header::SET_COOKIE));
    assert!(commands.try_recv().is_err());

    for (status, clear_cookie) in [(503, false), (204, true)] {
        let response = client
            .post(format!("{url}/auth/logout"))
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, format!("{COOKIE}={HANDLE}"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), status);
        assert_eq!(response.headers().contains_key(header::SET_COOKIE), clear_cookie);
        if clear_cookie {
            assert_eq!(
                response.headers()[header::SET_COOKIE],
                format!("{COOKIE}=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0")
            );
        }
        let command = commands.try_recv().expect("session revocation");
        assert_eq!(command.get_str("delete").unwrap(), "eg_auth_sessions");
        let deletes = command.get_array("deletes").unwrap();
        assert_eq!(deletes.len(), 1);
        let target = deletes[0].as_document().unwrap();
        assert_eq!(target.get_i32("limit").unwrap(), 1);
        assert_eq!(
            target.get_document("q").unwrap(),
            &doc! {
                "_id": URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, HANDLE.as_bytes())),
                "kind": "session",
            }
        );
        assert!(commands.try_recv().is_err());
    }

    server.abort();
    peer.abort();
}

#[tokio::test]
async fn both_session_views_return_the_exact_admitted_principal() {
    use axum::extract::Form;
    use std::collections::HashMap;

    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let fixture_issuer = issuer.clone();
    let idp = tokio::spawn(async move {
        let routes = Router::new().route(
            "/oauth/introspect",
            post(move |Form(form): Form<HashMap<String, String>>| {
                let issuer = fixture_issuer.clone();
                async move {
                    assert_eq!(form["token_type_hint"], "access_token");
                    Json(json!({
                        "active": form["token"] == "fixture-active",
                        "sub": "fixture-subject",
                        "iss": issuer,
                        "exp": u64::MAX,
                        "token_type": "access",
                        "permissions": ["fixture:second", "fixture:first", "fixture:second"],
                    }))
                }
            }),
        );
        axum::serve(listener, routes).await.unwrap();
    });
    let (db, mut commands, peer) = recording_db([]).await;
    let (browser_url, browser_server) = serve(Arc::new(browser(&db, &issuer)).routes()).await;
    let (portal_url, portal_server) =
        serve(cma_service_auth::session::router(identity(&issuer))).await;

    let http = reqwest::Client::new();
    let expected = json!({
        "authenticated": true,
        "subject": "fixture-subject",
        "permissions": ["fixture:second", "fixture:first", "fixture:second"],
        "expires_at": u64::MAX,
    });
    for base in [browser_url, portal_url] {
        let url = format!("{base}/auth/session");
        let wrong_method = http
            .post(&url)
            .bearer_auth("fixture-active")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong_method.status().as_u16(), 405);
        let accepted = http
            .get(&url)
            .bearer_auth("fixture-active")
            .send()
            .await
            .unwrap();
        assert_eq!(accepted.status().as_u16(), 200);
        assert_eq!(accepted.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(accepted.json::<serde_json::Value>().await.unwrap(), expected);

        let refused = http
            .get(&url)
            .bearer_auth("fixture-inactive")
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status().as_u16(), 401);
        assert_eq!(refused.headers()[header::CACHE_CONTROL], "no-store");
        let body = refused.json::<serde_json::Value>().await.unwrap();
        assert!(body.get("subject").is_none());
        assert!(body.get("permissions").is_none());
    }

    assert!(commands.try_recv().is_err());
    browser_server.abort();
    portal_server.abort();
    idp.abort();
    peer.abort();
}

fn payload(bytes: Vec<u8>) -> Document {
    doc! {"payload": Binary { subtype: BinarySubtype::Generic, bytes }}
}

fn encrypted_transaction() -> Document {
    let mut bytes = serde_json::to_vec(&json!({"verifier":"fixture-verifier"})).unwrap();
    let nonce = [0; 12];
    let hash = URL_SAFE_NO_PAD.encode(digest::digest(&digest::SHA256, HANDLE.as_bytes()));
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_256_GCM, &KEY).unwrap());
    key.seal_in_place_append_tag(
        aead::Nonce::assume_unique_for_key(nonce),
        aead::Aad::from(format!("{COOKIE}:transaction:{hash}").as_bytes()),
        &mut bytes,
    )
    .unwrap();
    payload([nonce.to_vec(), bytes].concat())
}

fn empty_find() -> Document {
    doc! {"ok": 1, "cursor": {"id": 0_i64, "ns": "browser_fixture.eg_auth_sessions", "firstBatch": []}}
}
fn find_row(row: Document) -> Document {
    doc! {"ok": 1, "cursor": {"id": 0_i64, "ns": "browser_fixture.eg_auth_sessions", "firstBatch": [row]}}
}

async fn recording_db(
    replies: impl IntoIterator<Item = Document>,
) -> (Database, mpsc::UnboundedReceiver<Document>, JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let db = fixture_database(listener.local_addr().unwrap()).await;
    let (observed, commands) = mpsc::unbounded_channel();
    let replies = Arc::new(Mutex::new(replies.into_iter().collect::<VecDeque<_>>()));
    let peer = tokio::spawn(async move {
        let mut connections = JoinSet::new();
        loop {
            tokio::select! {
                next = listener.accept() => { let (socket, _) = next.unwrap(); connections.spawn(mongo_connection(socket, observed.clone(), replies.clone())); }
                Some(result) = connections.join_next() => result.unwrap().unwrap(),
            }
        }
    });
    (db, commands, peer)
}

fn read_mongo_command(body: &[u8]) -> Document {
    assert_eq!(body[4], 0);
    let mut sections = io::Cursor::new(&body[5..]);
    let mut command = Document::from_reader(&mut sections).unwrap();
    let remaining = &body[5 + sections.position() as usize..];
    if let Some((kind, sequence)) = remaining.split_first() {
        assert_eq!(*kind, 1);
        let size = i32::from_le_bytes(sequence[..4].try_into().unwrap()) as usize;
        assert_eq!(size, sequence.len());
        let name_end = sequence[4..].iter().position(|byte| *byte == 0).unwrap() + 4;
        let identifier = &sequence[4..name_end];
        let documents = &sequence[name_end + 1..];
        let mut records = io::Cursor::new(documents);
        let mut values = Vec::new();
        while records.position() < documents.len() as u64 {
            values.push(Document::from_reader(&mut records).unwrap());
        }
        command.insert(std::str::from_utf8(identifier).unwrap(), values);
    }
    command
}

async fn mongo_connection(
    mut socket: TcpStream,
    observed: mpsc::UnboundedSender<Document>,
    replies: Arc<Mutex<VecDeque<Document>>>,
) -> io::Result<()> {
    loop {
        let mut header = [0u8; 16];
        match socket.read_exact(&mut header).await {
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        }
        let length = i32::from_le_bytes(header[..4].try_into().unwrap());
        assert!((21..131_072).contains(&length));
        assert_eq!(i32::from_le_bytes(header[12..].try_into().unwrap()), 2013);
        let mut message = vec![0; length as usize - header.len()];
        socket.read_exact(&mut message).await?;
        let command = read_mongo_command(&message);
        let reply = if command.get_str("$db").ok() == Some("admin")
            && command
                .keys()
                .next()
                .is_some_and(|name| name == "hello" || name.eq_ignore_ascii_case("ismaster"))
        {
            doc! {"ok": 1, "isWritablePrimary": true, "ismaster": true,
            "minWireVersion": 0, "maxWireVersion": 25,
            "maxBsonObjectSize": 16_777_216, "maxMessageSizeBytes": 48_000_000,
            "maxWriteBatchSize": 100_000}
        } else {
            observed.send(command).unwrap();
            replies
                .lock()
                .await
                .pop_front()
                .expect("unexpected extra MongoDB command")
        };
        let bson = mongodb::bson::serialize_to_vec(&reply).unwrap();
        let mut message = Vec::new();
        message.extend_from_slice(&(21 + bson.len() as i32).to_le_bytes());
        message.extend_from_slice(&1_i32.to_le_bytes());
        message.extend_from_slice(&header[4..8]);
        message.extend_from_slice(&2013_i32.to_le_bytes());
        message.extend_from_slice(&[0; 5]);
        message.extend_from_slice(&bson);
        socket.write_all(&message).await?;
    }
}

#[test]
fn browser_validator_preserves_the_exact_bson_schema() {
    let expected = mongodb::bson::doc! {
        "$jsonSchema": {
            "bsonType": "object",
            "additionalProperties": false,
            "required": ["_id", "kind", "payload", "expires_at"],
            "properties": {
                "_id": {"bsonType": "string"},
                "kind": {"enum": ["transaction", "session"]},
                "payload": {"bsonType": "binData"},
                "expires_at": {"bsonType": "date"},
            },
        },
    };
    let actual = cma_service_auth::browser::validator();
    assert_eq!(
        mongodb::bson::serialize_to_vec(&actual).unwrap(),
        mongodb::bson::serialize_to_vec(&expected).unwrap(),
    );
}
