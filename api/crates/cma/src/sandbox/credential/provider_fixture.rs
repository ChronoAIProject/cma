use super::*;

#[derive(Default)]
pub(super) struct ProviderState {
    pub(super) mints: Arc<AtomicUsize>,
    pub(super) revoke_failures: AtomicUsize,
    pub(super) revoked: Mutex<Vec<String>>,
    pub(super) mint_requests: Mutex<Vec<serde_json::Value>>,
    pub(super) rebound: AtomicBool,
    pub(super) actor: String,
    pub(super) seed_services: Option<Vec<ServiceId>>,
    issued: Mutex<BTreeMap<String, String>>,
}

async fn services(State(state): State<Arc<ProviderState>>) -> Json<serde_json::Value> {
    let mut services = vec![
        serde_json::json!({
            "id": "provider-service-id",
            "slug": "service-a",
            "name": "Service A",
            "is_active": true
        }),
        serde_json::json!({
            "id": "provider-github-id",
            "slug": "api-github",
            "name": "GitHub",
            "is_active": true
        }),
    ];
    if let Some(seed_services) = &state.seed_services {
        services.extend(seed_services.iter().map(|service| {
            serde_json::json!({
                "id": format!("fixture-provider-{}", service.as_str()),
                "slug": service.as_str(),
                "name": service.as_str(),
                "is_active": true,
            })
        }));
    } else {
        services.extend([
            serde_json::json!({
                "id": "provider-baseline-model-id",
                "slug": "baseline-model",
                "name": "Baseline Model",
                "is_active": true
            }),
            serde_json::json!({
                "id": "provider-chrono-model-id",
                "slug": "chrono-llm-public",
                "name": "Public Model",
                "is_active": true
            }),
            serde_json::json!({
                "id": "provider-profile-service-id",
                "slug": "profile-service",
                "name": "Profile Service",
                "is_active": true
            }),
        ]);
    }
    Json(serde_json::Value::Array(services))
}

async fn mint(
    State(state): State<Arc<ProviderState>>,
    Json(body): Json<serde_json::Value>,
) -> Json<serde_json::Value> {
    state.mint_requests.lock().unwrap().push(body.clone());
    let number = state.mints.fetch_add(1, Ordering::SeqCst) + 1;
    let response = serde_json::json!({
        "id": format!("provider-key-{number}"),
        "full_key": format!("plaintext-key-{number}"),
        "scopes": "proxy read",
        "state_version": number,
        "allowed_service_ids": body["allowed_service_ids"],
        "allowed_node_ids": body["allowed_node_ids"],
        "allow_all_services": false,
        "allow_all_nodes": false
    });
    if let Some(name) = body["name"].as_str() {
        let id = response["id"].as_str().unwrap().to_owned();
        state.issued.lock().unwrap().insert(id, name.to_owned());
    }
    Json(response)
}

async fn list_issued(State(state): State<Arc<ProviderState>>) -> Json<serde_json::Value> {
    let issued = state.issued.lock().unwrap();
    let keys: Vec<_> = issued
        .iter()
        .map(|(id, name)| serde_json::json!({"id": id, "name": name}))
        .collect();
    Json(serde_json::json!({"keys": keys}))
}

async fn revoke(State(state): State<Arc<ProviderState>>, Path(id): Path<String>) -> StatusCode {
    state.revoked.lock().expect("revoked lock").push(id.clone());
    if state
        .revoke_failures
        .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |remaining| {
            remaining.checked_sub(1)
        })
        .is_ok()
    {
        StatusCode::SERVICE_UNAVAILABLE
    } else {
        state.issued.lock().unwrap().remove(&id);
        StatusCode::NO_CONTENT
    }
}

pub(super) async fn provider() -> (String, Arc<ProviderState>, tokio::task::JoinHandle<()>) {
    provider_with_seed_services("owner", None).await
}

pub(super) async fn provider_with_seed_services(
    actor: &str,
    seed_services: Option<Vec<ServiceId>>,
) -> (String, Arc<ProviderState>, tokio::task::JoinHandle<()>) {
    let state = Arc::new(ProviderState {
        actor: actor.to_owned(),
        seed_services,
        ..Default::default()
    });
    let app = Router::new()
        .route("/api/v1/user-services", get(services))
        .route("/api/v1/api-keys/scope-plan", post(node_access_tests::plan))
        .route("/proxy", get(node_access_tests::proxy))
        .route("/api/v1/api-keys", post(mint).get(list_issued))
        .route("/api/v1/api-keys/{id}", delete(revoke))
        .with_state(Arc::clone(&state));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("provider fixture binds");
    let base_url = format!(
        "http://{}",
        listener.local_addr().expect("provider address")
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, app)
            .await
            .expect("provider fixture serves");
    });
    (base_url, state, server)
}
