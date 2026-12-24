use super::*;
use axum::{http::StatusCode, routing::get, Router};
use cma_service_auth::signing_keys::{FetchFuture, Fetcher};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::{RwLock, Semaphore};
use tokio::time::timeout;

fn config(jwks_url: String) -> Config {
    Config {
        issuer: "https://nyx.example".into(),
        jwks_url,
        audience: "https://cma.example/agent-manager".into(),
        service_id: "cma-service".into(),
    }
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
fn claims(at: i64) -> Value {
    json!({"sub":"owner","iss":"https://nyx.example","aud":"https://cma.example/agent-manager",
        "iat":at,"exp":at+60,"jti":"assertion-1","nyx_service_id":"cma-service",
        "permissions":["cma:sandbox:use","cma:agent:write"],"roles":[],"groups":[],
        "name":" Owner ","email":"owner@example.test"})
}
fn key_set() -> Value {
    json!({"keys":[Signer::primary().key("key-1")]})
}
fn verify_locally(raw: &str, at: i64) -> Result<VerifiedIdentity, VerifyError> {
    KeySet::parse(key_set().to_string().as_bytes())?
        .verify(&Token::parse(raw)?)?
        .validate(&config("https://nyx.example/jwks".into()), at)
}

fn forged_token(kid: &str) -> String {
    format!(
        "{}.{}.{}",
        URL_SAFE_NO_PAD.encode(json!({"alg":"RS256","typ":"JWT","kid":kid}).to_string()),
        URL_SAFE_NO_PAD.encode("{}"),
        URL_SAFE_NO_PAD.encode([0_u8; 256])
    )
}

struct Gate {
    held: AtomicBool,
    entered: Semaphore,
    released: Semaphore,
    completed: Semaphore,
}
impl Gate {
    fn new() -> Self {
        Self {
            held: AtomicBool::new(false),
            entered: Semaphore::new(0),
            released: Semaphore::new(0),
            completed: Semaphore::new(0),
        }
    }
    fn hold(&self) {
        self.held.store(true, Ordering::SeqCst);
    }
    async fn wait_for_entry(&self) {
        timeout(Duration::from_secs(1), self.entered.acquire())
            .await
            .expect("JWKS handler entered")
            .unwrap()
            .forget();
    }
    async fn wait_for_completion(&self) {
        timeout(Duration::from_secs(1), self.completed.acquire())
            .await
            .expect("JWKS fetch completed")
            .unwrap()
            .forget();
    }
    fn release(&self) {
        self.held.store(false, Ordering::SeqCst);
        self.released.add_permits(1);
    }
}

struct Fixture {
    verifier: Arc<Verifier>,
    body: Arc<RwLock<String>>,
    status: Arc<RwLock<StatusCode>>,
    calls: Arc<AtomicUsize>,
    redirected: Arc<AtomicUsize>,
    gate: Arc<Gate>,
    server: Option<tokio::task::JoinHandle<()>>,
}
impl Fixture {
    async fn new() -> Self {
        let body = Arc::new(RwLock::new(key_set().to_string()));
        let status = Arc::new(RwLock::new(StatusCode::OK));
        let calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Gate::new());
        let fetcher = Arc::new(FakeFetcher {
            body: body.clone(),
            status: status.clone(),
            calls: calls.clone(),
            gate: gate.clone(),
        });
        let cache = Cache::with_fetcher(
            signing_keys::Config::new(CACHE_TTL, 1),
            KeySet::parse,
            transport_error,
            fetcher,
        );
        Self {
            verifier: Arc::new(Verifier {
                config: config("https://nyx.example/jwks".into()),
                cache,
            }),
            body,
            status,
            calls,
            gate,
            redirected: Arc::new(AtomicUsize::new(0)),
            server: None,
        }
    }
    async fn new_http() -> Self {
        let body = Arc::new(RwLock::new(key_set().to_string()));
        let status = Arc::new(RwLock::new(StatusCode::OK));
        let calls = Arc::new(AtomicUsize::new(0));
        let redirected = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(Gate::new());
        let (returned, response_status, counter) = (body.clone(), status.clone(), calls.clone());
        let redirect_counter = redirected.clone();
        let request_gate = gate.clone();
        let app = Router::new()
            .route(
                "/jwks",
                get(move || {
                    let (body, status, counter) =
                        (returned.clone(), response_status.clone(), counter.clone());
                    let gate = request_gate.clone();
                    async move {
                        counter.fetch_add(1, Ordering::SeqCst);
                        if gate.held.load(Ordering::SeqCst) {
                            gate.entered.add_permits(1);
                            timeout(Duration::from_secs(1), gate.released.acquire())
                                .await
                                .expect("JWKS handler released")
                                .unwrap()
                                .forget();
                        }
                        (
                            *status.read().await,
                            [("location", "/redirect-target")],
                            body.read().await.clone(),
                        )
                    }
                }),
            )
            .route(
                "/redirect-target",
                get(move || {
                    let counter = redirect_counter.clone();
                    async move {
                        counter.fetch_add(1, Ordering::SeqCst);
                        "redirected"
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/jwks", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self {
            verifier: Arc::new(Verifier::new(config(url)).unwrap()),
            body,
            status,
            calls,
            redirected,
            gate,
            server: Some(server),
        }
    }
    fn requests(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
    async fn permit_refresh(&self) {
        if self.server.is_some() {
            tokio::time::sleep(Duration::from_secs(5)).await;
        } else {
            tokio::time::advance(Duration::from_secs(5)).await;
        }
    }
    async fn expire_cache(&self) {
        tokio::time::advance(CACHE_TTL).await;
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if let Some(server) = &self.server {
            server.abort();
        }
    }
}
struct FakeFetcher {
    body: Arc<RwLock<String>>,
    status: Arc<RwLock<StatusCode>>,
    calls: Arc<AtomicUsize>,
    gate: Arc<Gate>,
}
impl Fetcher for FakeFetcher {
    fn fetch<'a>(&'a self, _: &'a str, max_body_bytes: usize) -> FetchFuture<'a> {
        Box::pin(async move {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if self.gate.held.load(Ordering::SeqCst) {
                self.gate.entered.add_permits(1);
                self.gate.released.acquire().await.unwrap().forget();
            }
            if !self.status.read().await.is_success() {
                return Err(TransportFailure::Transient {
                    cause: TransportCause::Http503,
                    retry_after: None,
                });
            }
            let bytes = self.body.read().await.as_bytes().to_vec();
            if bytes.len() > max_body_bytes {
                return Err(TransportFailure::Bounds);
            }
            self.gate.completed.add_permits(1);
            Ok(bytes)
        })
    }
}

#[path = "jwt_tests/cache.rs"]
mod cache_tests;
#[path = "jwt_tests/claims.rs"]
mod claims_tests;

#[path = "jwt_tests/outages.rs"]
mod outages;
#[path = "jwt_tests/principal.rs"]
mod principal;
