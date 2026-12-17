use super::*;
use axum::{extract::Form, Extension, Json};
use std::collections::HashMap;

pub(super) struct Provider {
    pub base: String,
    pub reply: Arc<RwLock<Option<Fault>>>,
    pub gate: Arc<Gate>,
    pub calls: Arc<AtomicUsize>,
    pub arrivals: Arc<std::sync::Mutex<Vec<(String, tokio::time::Instant)>>>,
    pub token_calls: Arc<AtomicUsize>,
    pub jwks_calls: Arc<AtomicUsize>,
    pub token_delay: Arc<RwLock<Duration>>,
    pub jwks_delay: Arc<RwLock<Duration>>,
    server: tokio::task::JoinHandle<()>,
}
impl Drop for Provider {
    fn drop(&mut self) {
        self.server.abort();
    }
}

async fn answer(fault: &RwLock<Option<Fault>>, gate: &Gate, body: Value) -> Response {
    let fault = *fault.read().await;
    match fault {
        Some(Fault::Http503) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Some(Fault::RateLimited) => (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, RETRY_AFTER.as_secs().to_string())],
        )
            .into_response(),
        Some(Fault::LongBackoff) => (
            StatusCode::TOO_MANY_REQUESTS,
            [(header::RETRY_AFTER, LONG_BACKOFF.as_secs().to_string())],
        )
            .into_response(),
        Some(Fault::Hung) => {
            gate.reached.notify_one();
            gate.release.notified().await;
            Json(body).into_response()
        }
        Some(Fault::Truncated) => {
            use futures_util::StreamExt;
            let stream = futures_util::stream::once(async { Ok::<_, std::io::Error>("{") }).chain(
                futures_util::stream::once(async {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    Err::<&str, _>(std::io::Error::other("interrupted fixture body"))
                }),
            );
            axum::body::Body::from_stream(stream).into_response()
        }
        value => {
            if value == Some(Fault::Delayed) {
                tokio::time::sleep(DELAY).await;
            }
            Json(body).into_response()
        }
    }
}
impl Provider {
    pub async fn new() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let reply = Arc::new(RwLock::new(None));
        let gate = Arc::new(Gate::default());
        let calls = Arc::new(AtomicUsize::new(0));
        let arrivals = Arc::new(std::sync::Mutex::new(Vec::new()));
        let observed = arrivals.clone();
        let token_calls = Arc::new(AtomicUsize::new(0));
        let jwks_calls = Arc::new(AtomicUsize::new(0));
        let token_delay = Arc::new(RwLock::new(Duration::ZERO));
        let jwks_delay = Arc::new(RwLock::new(Duration::ZERO));
        let app = Router::new()
            .route("/userinfo", get({
                let (reply, calls) = (reply.clone(), calls.clone());
                move |Extension(gate): Extension<Arc<Gate>>| { let (reply, calls) = (reply.clone(), calls.clone()); async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    answer(&reply, &gate, json!({"sub":"owner", "permissions":["cma:sandbox:use"]})).await
                }}
            }))
            .route("/introspect", post({
                let (reply, calls) = (reply.clone(), calls.clone());
                move |Extension(gate): Extension<Arc<Gate>>, Form(form): Form<HashMap<String, String>>| {
                    let (reply, calls) = (reply.clone(), calls.clone()); async move {
                        calls.fetch_add(1, Ordering::SeqCst);
                        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
                        let mut body = json!({"active":true,"sub":"owner", "permissions":["cma:sandbox:use"]});
                        match form.get("token_type_hint").map(String::as_str) {
                            Some("api_key") => {
                                body["aud"] = json!("fixture-service"); body["token_type"] = json!("api_key"); body["scope"] = json!("proxy");
                            }
                            Some("resource_request") => {
                                body["aud"] = json!("fixture-service"); body["token_type"] = json!("resource_request"); body["scope"] = json!("proxy");
                                body["independent_commands"] = json!(false);
                                body["iss"] = json!("https://identity.example.test");
                                body["jti"] = json!(uuid::Uuid::new_v4().to_string());
                                body["iat"] = json!(now); body["exp"] = json!(now + 60);
                                body["resource_request"] = json!({"version":1,"method":form["request_method"],
                                    "path_and_query":form["request_path_and_query"],"body_sha256":form["request_body_sha256"],
                                    "content_type":form.get("request_content_type"),"idempotency_key_sha256":null});
                            }
                            _ => {}
                        }
                        answer(&reply, &gate, body).await
                    }
                }
            }))
            .route("/token", post({
                let (reply, calls, tokens) = (reply.clone(), calls.clone(), token_calls.clone());
                let delay = token_delay.clone();
                move |Extension(gate): Extension<Arc<Gate>>| { let (reply, calls, tokens, delay) = (reply.clone(), calls.clone(), tokens.clone(), delay.clone()); async move {
                    calls.fetch_add(1, Ordering::SeqCst); tokens.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(*delay.read().await).await;
                    answer(&reply, &gate, json!({"access_token":"renewed-fixture","expires_in":3600})).await
                }}
            }))
            .route("/jwks", get({
                let (reply, calls, keys) = (reply.clone(), calls.clone(), jwks_calls.clone());
                let delay = jwks_delay.clone();
                move |Extension(gate): Extension<Arc<Gate>>| { let (reply, calls, keys, delay) = (reply.clone(), calls.clone(), keys.clone(), delay.clone()); async move {
                    calls.fetch_add(1, Ordering::SeqCst); keys.fetch_add(1, Ordering::SeqCst);
                    tokio::time::sleep(*delay.read().await).await;
                    answer(&reply, &gate, json!({"keys":[Signer::primary().key("fixture-key")]})).await
                }}
            }))
            .layer(Extension(gate.clone()))
            .layer(axum::middleware::from_fn(
                move |request: axum::extract::Request, next: axum::middleware::Next| {
                    observed.lock().unwrap().push((
                        request.uri().path().to_owned(),
                        tokio::time::Instant::now(),
                    ));
                    next.run(request)
                },
            ));
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            base,
            reply,
            gate,
            calls,
            arrivals,
            token_calls,
            jwks_calls,
            token_delay,
            jwks_delay,
            server,
        }
    }
}
