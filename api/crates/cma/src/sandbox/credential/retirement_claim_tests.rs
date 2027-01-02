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

struct RecordedCustody {
    owner: Arc<Owner>,
    materials: Vec<CredentialMaterial>,
    revocations: Vec<CredentialRevocation>,
}

#[async_trait::async_trait]
impl SandboxCredentialCustody for RecordedCustody {
    async fn list(
        &self,
        id: &SandboxId,
    ) -> Result<Vec<CredentialMaterial>, CredentialCustodyError> {
        assert_eq!(id, &sandbox().id);
        self.owner.0.lock().unwrap().push("materials");
        Ok(self.materials.clone())
    }

    async fn revocations(
        &self,
        id: &SandboxId,
    ) -> Result<Vec<CredentialRevocation>, CredentialCustodyError> {
        assert_eq!(id, &sandbox().id);
        self.owner.0.lock().unwrap().push("revocations");
        Ok(self.revocations.clone())
    }

    async fn issuance(
        &self,
        _: &Sandbox,
    ) -> Result<Option<CredentialIssuance>, CredentialCustodyError> {
        self.owner.0.lock().unwrap().push("issuance");
        Ok(None)
    }

    async fn insert(&self, _: CredentialMaterial) -> Result<(), CredentialCustodyError> {
        unreachable!()
    }

    async fn get(
        &self,
        _: &SandboxId,
        _: u64,
    ) -> Result<Option<CredentialMaterial>, CredentialCustodyError> {
        unreachable!()
    }

    async fn delete(&self, _: &SandboxId, _: u64) -> Result<(), CredentialCustodyError> {
        unreachable!()
    }

    async fn queue_revocation(
        &self,
        _: CredentialRevocation,
    ) -> Result<(), CredentialCustodyError> {
        unreachable!()
    }

    async fn delete_revocation(
        &self,
        _: &SandboxId,
        _: &str,
    ) -> Result<(), CredentialCustodyError> {
        unreachable!()
    }
}

#[tokio::test]
async fn custody_reads_stop_at_the_first_decisive_row() {
    let owner = Arc::new(Owner::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback({
        let owner = owner.clone();
        move |request: axum::extract::Request| async move {
            assert_eq!(request.method(), "DELETE");
            assert_eq!(request.uri().path(), "/oauth/client-keys/key");
            owner.0.lock().unwrap().push("delete");
            StatusCode::OK
        }
    });
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let issuer = Arc::new(
        KeyIssuer::new(reqwest::Client::new(), base, "test")
            .with_client_retirement("client", "fixture"),
    );
    let hit = material(sandbox().owner, "key");
    let miss = material(sandbox().owner, "other");
    let foreign = material(SubjectId::new("foreign"), "key");
    let debt = CredentialRevocation {
        owner: sandbox().owner,
        sandbox_id: sandbox().id,
        provider_key_id: "key".into(),
    };
    let wrong = CredentialRevocation {
        owner: SubjectId::new("foreign"),
        ..debt.clone()
    };
    for (local, materials, revocations, expected, events) in [
        (
            true,
            vec![foreign.clone()],
            vec![wrong.clone()],
            Ok(true),
            vec!["issuance", "access", "claim", "delete", "claim"],
        ),
        (
            false,
            vec![miss.clone(), hit.clone(), foreign.clone()],
            vec![wrong.clone()],
            Ok(true),
            vec![
                "materials",
                "issuance",
                "access",
                "claim",
                "delete",
                "claim",
            ],
        ),
        (
            false,
            vec![foreign, hit.clone()],
            vec![debt.clone()],
            Err(CredentialError::Security(
                "credential custody crossed its sandbox boundary".into(),
            )),
            vec!["materials"],
        ),
        (
            false,
            vec![miss],
            vec![wrong.clone(), debt.clone()],
            Err(CredentialError::Security(
                "credential revocation crossed its sandbox boundary".into(),
            )),
            vec!["materials", "revocations"],
        ),
        (
            false,
            vec![],
            vec![debt, wrong],
            Ok(true),
            vec![
                "materials",
                "revocations",
                "issuance",
                "access",
                "claim",
                "delete",
                "claim",
            ],
        ),
        (
            false,
            vec![],
            vec![],
            Ok(false),
            vec!["materials", "revocations", "issuance", "access", "claim"],
        ),
    ] {
        let mut row = sandbox();
        if local {
            row.credential.delivered = true;
            row.credential.key_generation = hit.authority.generation;
            row.credential.current = Some(hit.authority.clone());
        }
        begin_retirement(&mut row);
        let custody = Arc::new(RecordedCustody {
            owner: owner.clone(),
            materials,
            revocations,
        });
        let controller = ManagedSandboxCredentials::new(issuer.clone(), owner.clone(), custody);
        let current = || {
            owner.0.lock().unwrap().push("claim");
            true
        };
        assert_eq!(
            controller
                .end_retired_key(&row, "key", true, &current)
                .await,
            expected
        );
        assert_eq!(*owner.0.lock().unwrap(), events);
        owner.0.lock().unwrap().clear();
    }
    server.abort();
}
