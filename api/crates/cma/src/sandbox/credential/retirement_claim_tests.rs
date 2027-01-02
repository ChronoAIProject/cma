use super::*;
use cma_auth::person_access::StoredAccess;

#[derive(Default)]
struct Owner(Mutex<Vec<&'static str>>);

#[async_trait::async_trait]
impl OwnerTokenSource for Owner {
    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        self.0.lock().unwrap().push("owner");
        Ok(None)
    }

    async fn retirement_access(&self, _: &SubjectId) -> Option<StoredAccess> {
        self.0.lock().unwrap().push("access");
        Some(StoredAccess::Absent)
    }
}

#[tokio::test]
async fn displaced_debt_rechecks_the_claim_after_delete() {
    for status in [StatusCode::OK, StatusCode::FORBIDDEN] {
        let owner = Arc::new(Owner::default());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let app = Router::new().fallback({
            let owner = owner.clone();
            move |request: axum::extract::Request| async move {
                assert_eq!(request.method(), "DELETE");
                assert_eq!(request.uri().path(), "/oauth/client-keys/former");
                owner.0.lock().unwrap().push("delete");
                status
            }
        });
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let controller = ManagedSandboxCredentials::new(
            Arc::new(
                KeyIssuer::new(reqwest::Client::new(), base, "test")
                    .with_client_retirement("client", "fixture"),
            ),
            owner.clone(),
            Arc::new(MemoryCustody::default()),
        );
        let mut row = sandbox();
        row.credential
            .queue_revoke("former".into(), row.updated_at.clone());
        let current = || {
            let mut events = owner.0.lock().unwrap();
            let live = !events.contains(&"delete");
            events.push(if live { "claim" } else { "lost" });
            live
        };
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        assert_eq!(
            controller
                .revoke_for_maintenance(&row, &row.credential.revoke_debt[0], deadline, &current)
                .await,
            Err(CredentialError::RenewalAuthorityUnavailable)
        );
        assert_eq!(
            *owner.0.lock().unwrap(),
            ["owner", "access", "claim", "delete", "lost"]
        );
        server.abort();
    }
}
