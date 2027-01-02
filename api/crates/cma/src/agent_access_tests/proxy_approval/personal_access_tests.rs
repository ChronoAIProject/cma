//! Exercise an existing personal handle without any browser sign-in or refresh token.
use super::*;
use crate::agent_access_worker::AgentAccessWorker;
use crate::store::agent_access_requests::{tests::finish_and_rotate, AgentAccessRecord};
use crate::trigger::CmaServiceConnectionBroker;
use cma_auth::{person_access::Renewal, AccessHandle};
use layer2_core::resource_access::ResourceAccessService;
use layer2_core::sandbox::{agent_io::AgentCommandService, store::SandboxStore};

pub(super) const RESOURCE: &str = "https://nyx.example/api/v1/proxy/s/cma";
const CALENDAR: &str = "https://nyx.example/api/v1/proxy/s/calendar";
const SCOPE: &str = "openid profile email roles proxy";

fn access_token() -> &'static str {
    static TOKEN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    TOKEN.get_or_init(|| {
        let claims = json!({
            "sub":"owner","client_id":"receiver","token_type":"access","scope":SCOPE,
            "jti":format!("caller.{}.00000000-0000-4000-8000-000000000001", "a".repeat(64)),
            "resources":[RESOURCE,CALENDAR],"allow_all_services":false,
            "allowed_service_ids":["calendar-route"],"allowed_node_ids":["route-node"],
            "allow_all_nodes":false
        });
        Signer::primary().token(&claims, "key-1")
    })
}

pub(super) fn introspection(form: &str) -> Option<Value> {
    let token = form
        .split('&')
        .find_map(|part| part.strip_prefix("token="))?;
    (token.starts_with("ey") && token == access_token()).then(|| {
        json!({
            "active":true,"sub":"owner","token_type":"access","permissions":["cma:sandbox:use"],
            "scope":SCOPE,"resource":[RESOURCE,CALENDAR],
            "exp":SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()+300
        })
    })
}

async fn approved() -> Fixture {
    let f = fixture(false).await;
    let owner = &f.pending.requester.owner;
    assert!(f.store.subject(owner).await.unwrap().is_none());
    let mut row = SubjectAuthState::new(
        owner.clone(),
        Authorization::new([Capability::UseOwnSandboxes]),
        Default::default(),
        Some(DurableSubjectTokens {
            access_token: SecretValue::new(access_token().into()),
            expires_at: SystemTime::now() + Duration::from_secs(300),
            refresh_token: None,
        }),
    );
    row.access_handle = Some(AccessHandle {
        binding_id: SecretValue::new("binding".into()),
        signing_key: SecretValue::new("fixture".into()),
    });
    assert!(f.store.insert_subject(row).await.unwrap());
    assert_eq!(
        f.person("owner", Some("person"), false, "approval").await,
        StatusCode::OK
    );
    let row = f.store.subject(owner).await.unwrap().unwrap();
    assert_eq!(row.renewal(), Renewal::Handle);
    assert!(row.tokens.unwrap().refresh_token.is_none());
    let saved = record(&f).await;
    assert_eq!(saved.phase, AgentAccessPhase::Connecting);
    assert_eq!(f.mints.load(Ordering::SeqCst), 0);
    assert_eq!(saved.requester, f.pending.requester);
    assert!(
        matches!(saved.decision, Some(AgentAccessDecision::Approved { authorization, .. })
        if authorization.authority_id.starts_with("personal:"))
    );
    f
}

async fn record(f: &Fixture) -> AgentAccessRecord {
    f.requests
        .agent_access_request(&f.pending.id)
        .await
        .unwrap()
        .unwrap()
}

async fn sandbox(f: &Fixture) -> layer2_core::sandbox::Sandbox {
    f.requests
        .get_sandbox(&f.pending.requester.sandbox_id)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn signed_person_with_only_a_handle_grants_the_service_and_delivers_the_key() {
    let f = approved().await;
    let saved = record(&f).await;
    let auth = reader(&f.base, f.store.clone());
    *auth.fixture_metadata().write().await = Some(f.metadata.clone());
    finish_and_rotate(f.requests.clone(), auth, &f.base, &saved).await;
    let done = record(&f).await;
    assert_eq!(done.phase, AgentAccessPhase::Succeeded);
    assert_eq!(f.mints.load(Ordering::SeqCst), 2);
    assert_eq!(done.requester.agent_id, f.pending.requester.agent_id);
    assert!(done.progress.delivered_credential.is_some());
    assert!(done.progress.notification_command_id.is_some());
    assert_eq!(
        sandbox(&f).await.credential.effective_reaches(),
        vec![ServiceId::new("calendar")]
    );
    f.close().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn losing_personal_access_after_signed_approval_ends_the_request_without_a_grant() {
    let f = approved().await;
    let before = sandbox(&f).await;
    assert!(!before
        .credential
        .effective_reaches()
        .contains(&ServiceId::new("calendar")));
    let owner = &f.pending.requester.owner;
    let mut row = f.store.subject(owner).await.unwrap().unwrap();
    // Match the cleared generation published at the end of a handle renewal.
    let previous = row.revision;
    let incarnation = row.incarnation.clone();
    row.tokens = None;
    row.access_handle = None;
    row.authorization = Authorization::none();
    row.token_generation += 1;
    row.revision += 1;
    assert!(f
        .store
        .replace_subject(&incarnation, previous, row)
        .await
        .unwrap());

    // The connection broker has no missing connections. The worker still uses
    // the original provider and its retained authority to authorize the grant.
    let mode = AuthMode::Trusted {
        subject: owner.to_string(),
    };
    let broker = Arc::new(
        CmaServiceConnectionBroker::from_auth_config(&mode, None, f.auth.clone()).unwrap(),
    );
    let access = Arc::new(ResourceAccessService::new(
        f.requests.clone(),
        f.auth.clone(),
    ));
    let commands = AgentCommandService::new(f.requests.clone(), access, f.auth.clone());
    let worker = AgentAccessWorker::new(
        f.requests.clone(),
        f.auth.clone(),
        broker,
        commands,
        "approval-worker".into(),
    );
    let (stop, shutdown) = tokio::sync::watch::channel(false);
    let task = worker.spawn(shutdown);
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let current = record(&f).await;
            if current.phase.terminal() {
                break current;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await;
    stop.send(true).unwrap();
    task.await.unwrap();
    let failed = result.unwrap();
    assert_eq!(failed.phase, AgentAccessPhase::Failed);
    assert_eq!(failed.error.as_deref(), Some("owner_authority_revoked"));
    assert!(failed.lease.is_none());
    assert_eq!(f.mints.load(Ordering::SeqCst), 0);
    assert!(failed.progress.grant_generation_floor.is_none());
    assert!(failed.progress.delivered_credential.is_none());
    assert!(failed.progress.notification_command_id.is_none());
    assert_eq!(sandbox(&f).await.credential, before.credential);
    f.close().await;
}
