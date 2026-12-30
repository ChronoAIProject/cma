use super::*;
use crate::store::agent_access_requests::tests::{compare_owner_decision, finish_and_rotate};
use layer2_core::sandbox::agent_io::PersonalCommandAdmissionAuthority;

#[derive(Default, Clone)]
struct DecisionLog(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for DecisionLog {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl DecisionLog {
    fn capture(&self) -> tracing::subscriber::DefaultGuard {
        let output = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .json()
                .without_time()
                .with_writer(move || output.clone())
                .finish(),
        )
    }

    fn check(&self, request: &str, kind: &str) {
        use sha2::{Digest, Sha256};
        let bytes = self.0.lock().unwrap();
        let lines = std::str::from_utf8(&bytes).unwrap();
        let mut events = lines
            .lines()
            .filter(|line| line.contains("agent_access_approved"));
        let event = events.next().unwrap();
        assert!(events.next().is_none());
        assert!(!event.contains("outside") && !event.contains("fixture"));
        let fields = &serde_json::from_str::<Value>(event).unwrap()["fields"];
        assert_eq!(fields["request_id"], request);
        assert_eq!(fields["approver"], kind);
        if kind == "agent_key" {
            assert_eq!(
                fields["key_id_sha256"],
                format!("{:x}", Sha256::digest(b"outside"))
            );
        } else {
            assert!(fields["key_id_sha256"].is_null());
        }
    }
}

impl Fixture {
    async fn approve_as(&self, kind: &str) -> axum::response::Response {
        let mut req = Request::post(self.path.as_str())
            .header("content-type", "application/json")
            .header("idempotency-key", "person-approval");
        if kind != "direct" {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            let mut signed = json!({"sub":"owner","iss":"https://nyx.example",
                "aud":"https://cma.example/agent-manager","iat":now,"exp":now+60,"jti":kind,
                "nyx_service_id":"cma-service","permissions":["cma:sandbox:use"],"principal_kind":"person"});
            if kind == "forwarded" {
                signed["principal_kind"] = json!("agent");
                signed["owner_sub"] = json!("owner");
                signed["api_key_id"] = json!("outside");
            }
            req = req.header(HEADER, Signer::primary().token(&signed, "key-1"));
        }
        if matches!(kind, "direct" | "forwarded") {
            req = req.header("authorization", format!("Bearer {}{}", "nyx_", "fixture"));
        }
        self.app
            .clone()
            .oneshot(
                req.body(Body::from(json!({"services":["calendar"]}).to_string()))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    pub(super) async fn require_login(&self, kind: &str) {
        let response = self.approve_as(kind).await;
        assert_eq!(response.status(), StatusCode::FORBIDDEN, "{kind}");
        let bytes = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&bytes).unwrap()["code"],
            "agent_access_owner_authority_required",
            "{kind}"
        );
        assert_eq!(
            self.requests
                .agent_access_request(&self.pending.id)
                .await
                .unwrap()
                .unwrap(),
            self.pending
        );
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn renewable_owner_login_is_refreshed_and_each_caller_writes_the_previous_owner_record() {
    for kind in ["direct", "forwarded", "signed"] {
        let f = fixture(true).await;
        let owner = &f.pending.requester.owner;
        let mut state = f.store.subject(owner).await.unwrap().unwrap();
        let tokens = state.tokens.as_mut().unwrap();
        tokens.expires_at = SystemTime::now() - Duration::from_secs(1);
        tokens.refresh_token = Some(SecretValue::new("synthetic-renewal".into()));
        f.store.put_subject(state).await.unwrap();
        let log = DecisionLog::default();
        let capture = log.capture();
        assert_eq!(f.approve_as(kind).await.status(), StatusCode::OK, "{kind}");
        let saved = f
            .requests
            .agent_access_request(&f.pending.id)
            .await
            .unwrap()
            .unwrap();
        let token = f
            .auth
            .delegated_credential_for(owner)
            .await
            .unwrap()
            .unwrap();
        assert!(token.expose() == "renewed-owner");
        let caller = layer2_core::Caller::new(
            owner.clone(),
            Authorization::new([Capability::UseOwnSandboxes]),
        );
        let personal = f
            .auth
            .personal_command_authority(&caller, token.expose())
            .await
            .unwrap();
        for retry in ["signed-retry", "direct", "forwarded"] {
            assert_eq!(
                f.approve_as(retry).await.status(),
                StatusCode::OK,
                "{kind} then {retry}"
            );
            assert_eq!(
                f.requests
                    .agent_access_request(&f.pending.id)
                    .await
                    .unwrap()
                    .unwrap(),
                saved
            );
        }
        drop(capture);
        log.check(
            &saved.id,
            if kind == "signed" {
                "signed_person"
            } else {
                "agent_key"
            },
        );
        let log = DecisionLog::default();
        let capture = log.capture();
        compare_owner_decision(&f.requests, &f.pending, personal, "person-approval").await;
        drop(capture);
        log.check(&saved.id, "owner");
        f.close().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn approval_finishes_and_rotates_after_the_approving_key_is_gone() {
    let f = fixture(true).await;
    assert_eq!(f.approve_as("direct").await.status(), StatusCode::OK);
    let saved = f
        .requests
        .agent_access_request(&f.pending.id)
        .await
        .unwrap()
        .unwrap();
    f.grants(json!({"state_version":4}));
    assert_eq!(f.approve_as("direct").await.status(), StatusCode::OK);
    f.grants(json!({"allowed_service_ids":["cma-route"]}));
    assert_eq!(f.approve_as("direct").await.status(), StatusCode::FORBIDDEN);
    f.grants(json!({"allowed_service_ids":["cma-route","calendar-route"],"expires_at":"2000-01-01T00:00:00Z"}));
    assert_eq!(f.approve_as("direct").await.status(), StatusCode::FORBIDDEN);
    f.active.store(false, Ordering::SeqCst);
    assert_eq!(
        f.approve_as("direct").await.status(),
        StatusCode::UNAUTHORIZED
    );
    let auth = reader(&f.base, f.store.clone());
    *auth.fixture_metadata().write().await = Some(f.metadata.clone());
    let reopened = crate::store::MongoSandboxStore::open(&f.client, &f.name)
        .await
        .unwrap();
    assert_eq!(
        reopened
            .agent_access_request(&saved.id)
            .await
            .unwrap()
            .unwrap(),
        saved
    );
    finish_and_rotate(Arc::new(reopened), auth, &f.base, &saved).await;
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_login_precedes_catalog_access_for_a_bound_proposal() {
    use crate::store::agent_access_requests::CatalogAdmission;
    use layer2_core::sandbox::agent_access_catalog::CatalogBinding;
    let mut f = fixture(false).await;
    let mut proposal = f.pending.proposal.clone();
    proposal.request_key = "bound-calendar".into();
    let catalog = CatalogAdmission {
        effective: vec![],
        bindings: vec![CatalogBinding {
            slug: ServiceId::new("calendar"),
            catalog_id: "calendar-catalog".into(),
            approval_fingerprint: "a".repeat(64),
        }],
    };
    let bound = f
        .requests
        .request_agent_access_with_catalog(f.pending.requester.clone(), proposal, Some(catalog))
        .await
        .unwrap();
    f.path = f.path.replace(&f.pending.id, &bound.id);
    f.pending = bound;
    for kind in ["direct", "forwarded", "signed"] {
        f.require_login(kind).await;
    }
    sign_in(&f.store).await;
    let mut expired = f
        .store
        .subject(&f.pending.requester.owner)
        .await
        .unwrap()
        .unwrap();
    expired.tokens.as_mut().unwrap().expires_at = SystemTime::now() - Duration::from_secs(1);
    f.store.put_subject(expired).await.unwrap();
    f.require_login("direct").await;
    // With owner authority, the same request reaches the offline catalog.
    sign_in(&f.store).await;
    assert_eq!(
        f.approve_as("signed").await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn key_replays_approval_after_a_second_approval_widens_the_sandbox() {
    let f = fixture(true).await;
    let store = &f.requests;
    assert_eq!(f.approve_as("direct").await.status(), StatusCode::OK);
    let first = store
        .agent_access_request(&f.pending.id)
        .await
        .unwrap()
        .unwrap();
    finish_and_rotate(store.clone(), f.auth.clone(), &f.base, &first).await;
    let completed = store
        .agent_access_request(&first.id)
        .await
        .unwrap()
        .unwrap();
    let Some(AgentAccessDecision::Approved { authorization, .. }) = &first.decision else {
        panic!("expected approval")
    };
    let mut proposal = first.proposal.clone();
    proposal.request_key = "add-another-service".into();
    proposal.services = vec!["original-service".into()];
    let second = store
        .request_agent_access(first.requester.clone(), proposal)
        .await
        .unwrap();
    let wider = vec![
        ServiceId::new("calendar"),
        ServiceId::new("original-service"),
    ];
    store
        .approve_agent_access(
            &second.requester.owner,
            &second.requester.agent_id,
            &second.id,
            wider.clone(),
            &[],
            authorization.clone(),
            "second-approval",
        )
        .await
        .unwrap();
    let claimed = store
        .claim_access_request("second-worker")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, second.id);
    store
        .grant_live_access_request_services(claimed.lease.as_ref().unwrap())
        .await
        .unwrap();
    assert_eq!(
        store
            .agent_access_effective_services(&first.requester)
            .await
            .unwrap(),
        wider
    );
    let replay = f.approve_as("direct").await.status();
    assert_eq!(
        store
            .agent_access_request(&first.id)
            .await
            .unwrap()
            .unwrap(),
        completed
    );
    f.close().await;
    assert_eq!(replay, StatusCode::OK);
}
