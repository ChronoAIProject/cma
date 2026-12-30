use super::*;
use crate::auth::persistence::SecretValue;
use crate::sandbox::{CredentialError, CredentialMaterial};
use layer2_core::{seconds_from_rfc3339, SandboxId, ServiceId};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

fn sandbox() -> Sandbox {
    let mut value = crate::store::agent_access_fixtures::sandbox("models-cache");
    value.credential.reaches = vec![ServiceId("chrono-llm-public".into())];
    value.profile.content.service_scopes = value.credential.reaches.clone();
    value
}
struct Material {
    value: Mutex<Option<CredentialMaterial>>,
    calls: AtomicUsize,
    wait_until: Option<SystemTime>,
}
#[async_trait::async_trait]
impl SandboxCredentialController for Material {
    async fn issue(
        &self,
        _: &Sandbox,
        _: u64,
        _: SystemTime,
    ) -> Result<CredentialMaterial, CredentialError> {
        panic!("discovery issued a credential")
    }
    async fn material(
        &self,
        _: &SandboxId,
        _: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some(remaining) = self
            .wait_until
            .and_then(|deadline| deadline.duration_since(SystemTime::now()).ok())
        {
            tokio::time::sleep(remaining + Duration::from_millis(10)).await;
        }
        Ok(self.value.lock().unwrap().clone())
    }
    async fn custodied(&self, _: &SandboxId) -> Result<Vec<CredentialMaterial>, CredentialError> {
        panic!("discovery listed custody")
    }
    async fn forget(&self, _: &SandboxId, _: u64) -> Result<(), CredentialError> {
        panic!("discovery removed custody")
    }
    async fn revoke(&self, _: &Sandbox, _: &str) -> Result<(), CredentialError> {
        panic!("discovery revoked custody")
    }
}

#[tokio::test]
async fn catalogue_rereads_gateway_and_refuses_missing_mismatched_expired_or_rotated_custody() {
    use axum::{http::StatusCode, response::IntoResponse, routing::get, Json, Router};
    let root = sandbox();
    root.validate().unwrap();
    let valid = CredentialMaterial {
        source: root.credential.source.clone(),
        github_route: None,
        sandbox_id: root.id.clone(),
        owner: root.owner.clone(),
        authority: root.credential.current.clone().unwrap(),
        value: SecretValue::new("synthetic-model-fixture".into()),
    };
    let custody = Arc::new(Material {
        value: Mutex::new(Some(valid.clone())),
        calls: AtomicUsize::new(0),
        wait_until: None,
    });
    let calls = Arc::new(AtomicUsize::new(0));
    let request_count = calls.clone();
    let delay_ms = Arc::new(AtomicUsize::new(0));
    let response_delay = delay_ms.clone();
    let revoked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let gateway_revoked = revoked.clone();
    let app = Router::new().route(
        "/api/v1/proxy/s/chrono-llm-public/models",
        get(move || {
            request_count.fetch_add(1, Ordering::SeqCst);
            let delay = response_delay.load(Ordering::SeqCst);
            let revoked = gateway_revoked.load(Ordering::SeqCst);
            async move {
                tokio::time::sleep(Duration::from_millis(delay as u64)).await;
                if revoked {
                    StatusCode::FORBIDDEN.into_response()
                } else {
                    Json(serde_json::json!({"data":[{"id":"gpt-6"}]})).into_response()
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let catalog = ChronoAgentModels::new(&origin, custody.clone()).unwrap();
    assert!(catalog.models(&root).await.is_ok());
    revoked.store(true, Ordering::SeqCst);
    assert_eq!(
        catalog.models(&root).await,
        Err(AgentModelCatalogError::AuthorityDenied)
    );
    revoked.store(false, Ordering::SeqCst);
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(custody.calls.load(Ordering::SeqCst), 2);
    for kind in 0..5 {
        let mut material = valid.clone();
        match kind {
            0 => material.owner = layer2_core::SubjectId("other".into()),
            1 => material.sandbox_id = SandboxId("other".into()),
            2 => material.authority.provider_state_version += 1,
            3 => material.value = SecretValue::new(String::new()),
            _ => {}
        }
        *custody.value.lock().unwrap() = (kind != 4).then_some(material);
        assert!(catalog.models(&root).await.is_err());
    }
    *custody.value.lock().unwrap() = Some(valid);
    let mut expired = root.clone();
    expired.credential.current.as_mut().unwrap().expires_at = "2026-01-01T00:00:00Z".into();
    assert!(catalog.models(&expired).await.is_err());
    let mut undelivered = root.clone();
    undelivered.credential.delivered = false;
    assert!(catalog.models(&undelivered).await.is_err());
    let mut rotated = root.clone();
    rotated.credential.key_generation += 1;
    rotated.credential.current.as_mut().unwrap().generation += 1;
    assert!(catalog.models(&rotated).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let mut expiring = root.clone();
    expiring.credential.current.as_mut().unwrap().expires_at =
        layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(2));
    custody.value.lock().unwrap().as_mut().unwrap().authority =
        expiring.credential.current.clone().unwrap();
    delay_ms.store(2000, Ordering::SeqCst);
    assert!(catalog.models(&expiring).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    server.abort();
}

#[tokio::test]
async fn catalogue_does_not_send_a_bearer_that_expires_during_custody_lookup() {
    use axum::{routing::get, Json, Router};
    use layer2_core::dependency_diagnostics::capture;

    let calls = Arc::new(AtomicUsize::new(0));
    let request_count = calls.clone();
    let app = Router::new().route(
        "/api/v1/proxy/s/chrono-llm-public/models",
        get(move || {
            request_count.fetch_add(1, Ordering::SeqCst);
            async { Json(serde_json::json!({"data":[{"id":"gpt-6"}]})) }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    {
        let mut root = sandbox();
        let authority = root.credential.current.as_mut().unwrap();
        authority.expires_at = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(2));
        let expiry = SystemTime::UNIX_EPOCH
            + Duration::from_secs(seconds_from_rfc3339(&authority.expires_at).unwrap());
        let custody = Arc::new(Material {
            value: Mutex::new(Some(CredentialMaterial {
                source: root.credential.source.clone(),
                github_route: None,
                sandbox_id: root.id.clone(),
                owner: root.owner.clone(),
                authority: authority.clone(),
                value: SecretValue::new("synthetic-model-fixture".into()),
            })),
            calls: AtomicUsize::new(0),
            wait_until: Some(expiry),
        });
        let catalog = ChronoAgentModels::new(&origin, custody.clone()).unwrap();
        let (result, failure) = capture(catalog.models(&root)).await;
        assert_eq!(custody.calls.load(Ordering::SeqCst), 1);
        assert_eq!(result, Err(AgentModelCatalogError::AuthorityDenied));
        assert_eq!(
            failure,
            Some(Failure::new(
                Dependency::AuthenticationAuthority,
                Reason::CredentialExpired,
            )),
        );
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
}
