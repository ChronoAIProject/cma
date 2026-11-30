//! Commands use durable proxy admission, never recast identity as human consent.
use super::*;
use crate::auth::nyxid_proxy::ProxyGrant;
use layer2_core::sandbox::store::PageRequest;
use sha2::{Digest as _, Sha256};

#[path = "nyxid_proxy_inventory_tests.rs"]
mod inventory;
#[path = "nyxid_proxy_sandbox_control_tests.rs"]
mod sandbox_controls;

const ISSUER: &str = "https://nyx.example.test";
const SERVICE: &str = "cma-service";
const OWNER_TOKEN: &str = "must-not-leak-access-token";

fn proxy_auth(fixture: &ResourceFixture) -> Arc<AuthState> {
    AuthState::with_store(
        fixture.identity.auth.fixture_mode().clone(),
        None,
        fixture.identity.store.clone(),
    )
    .with_agent_key_service(Some(SERVICE.into()))
    .with_identity_proxy(
        true,
        Some(ISSUER.into()),
        Some(format!("{ISSUER}/.well-known/jwks.json")),
        None,
    )
    .unwrap()
}

fn grant_id(grant: &ProxyGrant) -> [u8; 32] {
    Sha256::digest(
        serde_json::to_vec(&(
            "nyxid-proxy-admission-v1",
            &grant.issuer,
            &grant.service_id,
            &grant.subject,
            &grant.assertion_id,
        ))
        .unwrap(),
    )
    .into()
}

async fn seed_grant(fixture: &ResourceFixture) -> ProxyGrant {
    let owner = fixture
        .identity
        .store
        .subject(&SubjectId::new("owner"))
        .await
        .unwrap()
        .unwrap();
    // Signature ingress is exercised separately by jwt_tests. This fixture
    // begins at the immutable admission record created after verification.
    let mut grant = ProxyGrant {
        id: [0; 32],
        issuer: ISSUER.into(),
        service_id: SERVICE.into(),
        assertion_id: "verified-proxy-assertion".into(),
        subject: owner.subject,
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
        owner_incarnation: owner.incarnation,
    };
    grant.id = grant_id(&grant);
    assert!(fixture
        .identity
        .store
        .insert_proxy_grant(grant.clone())
        .await
        .unwrap());
    grant
}

fn context(auth: &AuthState, grant: &ProxyGrant, credential: &str) -> CallerContext {
    auth.resource_request_context(&RequestAuth {
        effective_config_read: None,
        binding: None,
        credential_source: CredentialSource::IdentityProxy {
            grant_digest: grant.id,
        },
        subject: grant.subject.clone(),
        authorization: grant.authorization.clone(),
        profile: Profile::default(),
        delegated_credential: Some(credential.into()),
    })
}

fn submission(key: &str) -> CommandSubmission {
    CommandSubmission {
        agent_id: layer2_core::AgentId("agent".into()),
        command: AgentCommand::message("proxy-admitted message"),
        idempotency_key: key.into(),
        expected_agent_revision: None,
        requested_model: None,
    }
}

fn service(fixture: &ResourceFixture, auth: Arc<AuthState>) -> Arc<AgentCommandService> {
    AgentCommandService::new(
        fixture.store.clone(),
        Arc::new(ResourceAccessService::new(
            fixture.store.clone(),
            auth.clone(),
        )),
        auth,
    )
}

async fn admitted(
    fixture: &ResourceFixture,
    auth: Arc<AuthState>,
    grant: &ProxyGrant,
) -> AdmittedAgentCommand {
    let context = context(&auth, grant, OWNER_TOKEN);
    assert_eq!(
        context.credential_source,
        CredentialSource::IdentityProxy {
            grant_digest: grant.id
        }
    );
    let accepted = service(fixture, auth)
        .admit(
            &context,
            OWNER_TOKEN,
            CommandSubmissionSource::Api,
            submission("proxy-request"),
        )
        .await
        .unwrap();
    fixture
        .store
        .get_command(&accepted.receipt.command_id)
        .await
        .unwrap()
        .unwrap()
}

async fn seed_assertion_grant(fixture: &ResourceFixture, assertion: &str) -> ProxyGrant {
    let owner = fixture
        .identity
        .store
        .subject(&SubjectId::new("owner"))
        .await
        .unwrap()
        .unwrap();
    let mut grant = ProxyGrant {
        id: [0; 32],
        issuer: ISSUER.into(),
        service_id: SERVICE.into(),
        assertion_id: assertion.into(),
        subject: owner.subject,
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
        owner_incarnation: owner.incarnation,
    };
    grant.id = grant_id(&grant);
    assert!(fixture
        .identity
        .store
        .insert_proxy_grant(grant.clone())
        .await
        .unwrap());
    grant
}

async fn admit_with(
    fixture: &ResourceFixture,
    auth: Arc<AuthState>,
    grant: &ProxyGrant,
    key: &str,
) -> layer2_core::ids::AgentCommandId {
    service(fixture, auth.clone())
        .admit(
            &context(&auth, grant, OWNER_TOKEN),
            OWNER_TOKEN,
            CommandSubmissionSource::Api,
            submission(key),
        )
        .await
        .unwrap()
        .receipt
        .command_id
}

include!("nyxid_proxy_command_tests/browser_custody_tests.rs");
include!("nyxid_proxy_command_tests/proxy_revocation_tests.rs");

struct SignedIngress {
    auth: Arc<AuthState>,
    server: tokio::task::JoinHandle<()>,
}

impl SignedIngress {
    async fn new(fixture: &ResourceFixture) -> Self {
        Self::with_audience(fixture, None, None).await
    }
    async fn with_audience(
        fixture: &ResourceFixture,
        public_url: Option<&str>,
        audience: Option<String>,
    ) -> Self {
        use crate::auth::nyxid_proxy::jwt::Signer;
        let keys = json!({"keys":[Signer::primary().key("proxy-test-key")]}).to_string();
        let app = Router::new().route(
            "/jwks",
            get(move || {
                let keys = keys.clone();
                async move { ([("content-type", "application/json")], keys) }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let jwks_url = format!("http://{}/jwks", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let mut mode = fixture.identity.auth.fixture_mode().clone();
        if let (
            AuthMode::Provider {
                public_url: current,
                ..
            },
            Some(public_url),
        ) = (&mut mode, public_url)
        {
            *current = public_url.into();
        }
        let auth = AuthState::with_store(mode, None, fixture.identity.store.clone())
            .with_agent_key_service(Some(SERVICE.into()))
            .with_identity_proxy(true, Some(ISSUER.into()), Some(jwks_url), audience)
            .unwrap();
        Self { auth, server }
    }
}

impl Drop for SignedIngress {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn signed_claims() -> Value {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    json!({
        "sub":"owner", "iss":ISSUER, "aud":"https://cma.example.test",
        "iat":now, "exp":now+60, "jti":uuid::Uuid::new_v4().to_string(),
        "nyx_service_id":SERVICE, "permissions":["cma:sandbox:use"],
        "name":"Signed owner", "roles":[], "groups":[],
    })
}

fn signed_headers(claims: &Value) -> HeaderMap {
    use crate::auth::nyxid_proxy::jwt::{Signer, HEADER};
    let mut headers = HeaderMap::new();
    headers.insert(
        HEADER,
        Signer::primary()
            .token(claims, "proxy-test-key")
            .parse()
            .unwrap(),
    );
    headers
}

#[tokio::test]
async fn signed_identity_header_resolves_into_real_write_and_restarted_worker_authority() {
    let fixture = ResourceFixture::with_owner("owner").await;
    *fixture.identity.control.introspection.write().await =
        Reply::json(json!({"active":true,"sub":"owner","permissions":["cma:*"]}));
    let ingress = SignedIngress::new(&fixture).await;
    let headers = signed_headers(&signed_claims());
    let request = ingress
        .auth
        .resolve_request(&headers)
        .await
        .unwrap()
        .unwrap();
    let CredentialSource::IdentityProxy { grant_digest } = request.credential_source else {
        panic!("signed proxy ingress must preserve its distinct authority");
    };
    assert_eq!(request.subject, SubjectId::new("owner"));
    assert_eq!(
        request.authorization,
        Authorization::new([Capability::UseOwnSandboxes])
    );
    let context = ingress.auth.resource_request_context(&request);
    let accepted = service(&fixture, ingress.auth.clone())
        .admit(
            &context,
            request.delegated_credential.as_deref().unwrap(),
            CommandSubmissionSource::Api,
            submission("signed-write"),
        )
        .await
        .unwrap();
    let command = fixture
        .store
        .get_command(&accepted.receipt.command_id)
        .await
        .unwrap()
        .unwrap();
    assert!(command
        .receipt
        .envelope
        .authorization
        .authority_id
        .starts_with("nyxid-proxy:"));
    let saved = fixture
        .identity
        .store
        .proxy_grant(&grant_digest)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.authorization, request.authorization);
    let restarted = proxy_auth(&fixture).with_proxy_require_request_proof(true);
    assert!(restarted.resolve_request(&headers).await.unwrap().is_none());
    let proof = restarted
        .authorize_resource_command(&fixture.access, &command.receipt.envelope)
        .await
        .unwrap();
    assert_eq!(proof.caller().authorization, saved.authorization);
    restarted
        .authorize_command_revival(&fixture.access, &command)
        .await
        .unwrap()
        .require_command(&command)
        .unwrap();
    let serialized = serde_json::to_string(&command).unwrap();
    assert!(!serialized.contains(
        headers[crate::auth::nyxid_proxy::jwt::HEADER]
            .to_str()
            .unwrap()
    ));
    assert!(!serialized.contains(OWNER_TOKEN));
    assert!(!ingress.auth.authorize_bot_request(&request).await.unwrap());
}

#[tokio::test]
async fn invalid_signed_ingress_never_falls_back_to_an_independent_owner_bearer() {
    use crate::auth::nyxid_proxy::jwt::{Signer, HEADER};
    let fixture = ResourceFixture::with_owner("owner").await;
    let ingress = SignedIngress::new(&fixture).await;
    for failure in [
        "signature",
        "issuer",
        "audience",
        "service",
        "expired",
        "duplicate",
    ] {
        let mut claims = signed_claims();
        match failure {
            "issuer" => claims["iss"] = json!("https://another-issuer.example"),
            "audience" => claims["aud"] = json!("https://another-api.example"),
            "service" => claims["nyx_service_id"] = json!("another-service"),
            "expired" => {
                claims["iat"] = json!(1);
                claims["exp"] = json!(61);
            }
            _ => {}
        }
        let mut headers = signed_headers(&claims);
        if failure == "signature" {
            headers.insert(
                HEADER,
                Signer::rotated()
                    .token(&claims, "proxy-test-key")
                    .parse()
                    .unwrap(),
            );
        }
        if failure == "duplicate" {
            headers.append(HEADER, headers[HEADER].clone());
        }
        // This bearer would independently resolve through the provider fixture.
        // Its presence cannot rescue an explicit invalid proxy assertion.
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {OWNER_TOKEN}").parse().unwrap(),
        );
        assert!(
            ingress
                .auth
                .resolve_request(&headers)
                .await
                .unwrap()
                .is_none(),
            "{failure}"
        );
    }
}

#[tokio::test]
async fn signed_foreign_subject_and_missing_permissions_cannot_acquire_owner_write_authority() {
    let fixture = ResourceFixture::with_owner("owner").await;
    *fixture.identity.control.introspection.write().await =
        Reply::json(json!({"active":true,"sub":"owner","permissions":["cma:*"]}));
    let ingress = SignedIngress::new(&fixture).await;
    for failure in ["foreign_subject", "no_permissions"] {
        let mut claims = signed_claims();
        if failure == "foreign_subject" {
            claims["sub"] = json!("another-owner");
        } else {
            claims["permissions"] = json!([]);
        }
        let request = ingress
            .auth
            .resolve_request(&signed_headers(&claims))
            .await
            .unwrap()
            .unwrap();
        if failure == "foreign_subject" {
            assert_eq!(request.subject, SubjectId::new("another-owner"));
            assert!(request.delegated_credential.is_none());
        } else {
            assert_eq!(request.authorization, Authorization::none());
        }
        let context = ingress.auth.resource_request_context(&request);
        assert!(
            service(&fixture, ingress.auth.clone())
                .admit(
                    &context,
                    request.delegated_credential.as_deref().unwrap_or(""),
                    CommandSubmissionSource::Api,
                    submission(failure),
                )
                .await
                .is_err(),
            "{failure}"
        );
    }
}

#[tokio::test]
async fn browser_domain_migration_preserves_only_the_explicit_proxy_audience() {
    let fixture = ResourceFixture::with_owner("owner").await;
    *fixture.identity.control.introspection.write().await =
        Reply::json(json!({"active":true,"sub":"owner","permissions":["cma:*"]}));
    let ingress = SignedIngress::with_audience(
        &fixture,
        Some("https://new-cma.example.test"),
        Some("https://cma.example.test".into()),
    )
    .await;
    let claims = signed_claims();
    assert!(ingress
        .auth
        .resolve_request(&signed_headers(&claims))
        .await
        .unwrap()
        .is_some());
    for rejected in [
        "https://new-cma.example.test",
        "https://foreign.example",
        "https://cma.example.test/",
    ] {
        let mut claims = claims.clone();
        claims["aud"] = json!(rejected);
        assert!(
            ingress
                .auth
                .resolve_request(&signed_headers(&claims))
                .await
                .unwrap()
                .is_none(),
            "{rejected}"
        );
    }
}
