use cma_api_rest::binding_route_rules::*;

#[test]
fn binding_generation_and_target_preserve_exact_inputs() {
    assert_eq!(binding_generation_header(None, false), Ok(None));
    assert_eq!(binding_generation_header(Some(b"1"), false), Ok(Some(1)));
    assert_eq!(
        binding_generation_header(Some(b"18446744073709551615"), false),
        Ok(Some(u64::MAX))
    );
    for value in [
        b"0".as_slice(),
        b"01",
        b"+1",
        b"-1",
        b"1,2",
        b"1 ",
        b"18446744073709551616",
        b"\xff",
        b"",
    ] {
        assert_eq!(binding_generation_header(Some(value), false), Err(()));
    }
    assert_eq!(binding_generation_header(Some(b"7"), true), Err(()));
    assert_eq!(
        binding_target(Some("agent"), Some("gateway")),
        BindingTargetPlan::Existing("agent")
    );
    assert_eq!(
        binding_target(None::<&str>, Some("gateway")),
        BindingTargetPlan::Profile(Some("gateway"))
    );
    assert_eq!(
        binding_target(None::<&str>, None::<&str>),
        BindingTargetPlan::Profile(None)
    );
}

#[test]
fn binding_advertisement_accepts_only_exact_schema_and_gateway() {
    assert!(binding_advertisement(
        1,
        b"cma_local_eg",
        Some(("https", 0, false, false))
    ));
    assert!(binding_advertisement(
        1,
        &[b'9'; 32],
        Some(("http", 0, false, false))
    ));
    assert!(!binding_advertisement(
        2,
        b"cmaeg",
        Some(("https", 0, false, false))
    ));
    assert!(!binding_advertisement(
        1,
        &[b'a'; 33],
        Some(("https", 0, false, false))
    ));
    assert!(!binding_advertisement(
        1,
        b"CMAEG",
        Some(("https", 0, false, false))
    ));
    assert!(!binding_advertisement(
        1,
        b"cma-eg",
        Some(("https", 0, false, false))
    ));
    assert!(!binding_advertisement(1, b"cmaeg", None));
    for parts in [
        ("https", 1, false, false),
        ("https", 0, true, false),
        ("https", 0, false, true),
        ("ftp", 0, false, false),
    ] {
        assert!(!binding_advertisement(1, b"cmaeg", Some(parts)));
    }
    let aliases = ["https://public.example/mcp"];
    let configured = Some("https://gateway.example/mcp");
    assert!(binding_gateway(
        configured,
        "https://gateway.example/mcp",
        &aliases
    ));
    assert!(binding_gateway(
        configured,
        "https://public.example/mcp",
        &aliases
    ));
    assert!(!binding_gateway(
        configured,
        "https://public.example/mcp?x=1",
        &aliases
    ));
    assert!(binding_gateway(
        None,
        "https://public.example/mcp?x=1",
        &aliases
    ));
}

#[test]
fn binding_conversation_retirement_and_replay_preserve_scope() {
    use BindingReadiness::{Provisioning, Ready, Unavailable};
    assert!(binding_conversation_id(b"chat_one"));
    assert!(binding_conversation_id(&[b'-'; 128]));
    assert!(!binding_conversation_id(b"short"));
    assert!(!binding_conversation_id(&[b'-'; 129]));
    assert!(!binding_conversation_id(b"chat.one"));
    assert_eq!(
        binding_attach(true, true, Unavailable, 4, None, true, b"x"),
        BindingConversationAction::Domain
    );
    assert_eq!(
        binding_attach(false, true, Provisioning, 4, Some(4), true, b"x"),
        BindingConversationAction::Conflict
    );
    assert_eq!(
        binding_attach(false, true, Unavailable, 4, Some(3), true, b"x"),
        BindingConversationAction::Conflict
    );
    assert_eq!(
        binding_attach(false, true, Unavailable, 4, Some(4), true, b"x"),
        BindingConversationAction::Unavailable
    );
    assert_eq!(
        binding_attach(false, true, Ready, 4, None, true, b"x"),
        BindingConversationAction::Conflict
    );
    assert_eq!(
        binding_attach(false, true, Ready, 4, None, false, b"x"),
        BindingConversationAction::InvalidIdentifier
    );
    assert_eq!(
        binding_attach(false, true, Ready, 4, Some(4), true, b"chat_one"),
        BindingConversationAction::Transport
    );
    assert_eq!(
        binding_remove(false, true, b"chat_one"),
        BindingRemovalAction::Transport
    );
    assert_eq!(
        binding_remove(false, true, b"x"),
        BindingRemovalAction::InvalidIdentifier
    );
    assert_eq!(
        binding_remove(true, true, b"x"),
        BindingRemovalAction::Domain
    );
    assert_eq!(
        binding_replay(true, b"inc_private"),
        (201, ConversationIdSource::Requested)
    );
    assert_eq!(
        binding_replay(false, b"conversation_1"),
        (200, ConversationIdSource::Stored)
    );
    assert_eq!(
        binding_replay(false, b"INC_private"),
        (200, ConversationIdSource::Stored)
    );
}

#[test]
fn binding_view_and_refusal_preserve_wire_contract() {
    assert_eq!(
        binding_result(Ok::<_, u16>("binding"), 200),
        Ok((200, "binding"))
    );
    assert_eq!(
        binding_result(Err::<u8, _>("retirement refused"), 204),
        Err("retirement refused")
    );
    assert_eq!(binding_state(BindingStatus::<&str>::Ready), ("ready", None));
    assert_eq!(
        binding_state(BindingStatus::Failed("reason")),
        ("failed", Some("reason"))
    );
    assert_eq!(conversation_state(ConversationStatus::Retiring), "retiring");
    assert_eq!(conversation_state(ConversationStatus::Retired), "retired");
    assert_eq!(
        binding_failure(BindingFailure::AdmissionPaused),
        BindingFailureReply::Pause
    );
    assert_eq!(
        binding_failure(BindingFailure::GlobalCapacity),
        BindingFailureReply::Capacity
    );
    assert_eq!(
        binding_failure(BindingFailure::Unavailable),
        BindingFailureReply::Problem(503, "binding_unavailable", true)
    );
    assert_eq!(
        binding_failure(BindingFailure::Conflict),
        BindingFailureReply::Problem(409, "binding_not_ready", false)
    );
    assert_eq!(
        binding_failure(BindingFailure::Reset("reset_example")),
        BindingFailureReply::Problem(409, "reset_example", false)
    );
}

use std::sync::Arc;

use axum::{
    body::{to_bytes, Body},
    http::{header, Method, Request, StatusCode},
    Router,
};
use cma_api_rest::{
    rest::{
        binding_conversation_reset_router, binding_router_with_native_tools_aliases_and_preparation,
    },
    AuthenticatedSubject,
};
use layer2_core::{
    profiles::{store::InMemoryProfileStore, AgentProvider, ProfileCapacityBounds},
    sandbox::{
        binding::{
            BindingCredentialCustody, BindingPolicy, BindingPreparationIntent, BindingResources,
            BindingService, BindingStore, ProvidedCredential,
        },
        store::InMemorySandboxStore,
        AgentRuntimeConnection, AgentRuntimeError, AgentRuntimeRegistry, AgentRuntimeTarget,
        AgentService, FixedSandboxCredentialPrerequisite, SandboxPolicy, SandboxService,
        WorkspaceService,
    },
    Authorization, Capability, CoreError, RuntimeCapabilities, RuntimeCapability, SandboxId,
    ServiceId, SubjectId,
};
use serde_json::{json, Value};
use tower::ServiceExt;

struct NoRuntime;

#[async_trait::async_trait]
impl AgentRuntimeRegistry for NoRuntime {
    async fn resolve(
        &self,
        _: &AgentRuntimeTarget,
    ) -> Result<AgentRuntimeConnection, AgentRuntimeError> {
        Err(AgentRuntimeError::NotFound)
    }
    async fn fence(&self, _: &layer2_core::AgentId, _: u64) -> Result<(), AgentRuntimeError> {
        Ok(())
    }
}

struct NoCredentialWrites;

#[async_trait::async_trait]
impl BindingCredentialCustody for NoCredentialWrites {
    async fn retain(
        &self,
        _: &SandboxId,
        _: &SubjectId,
        _: &[ServiceId],
        _: &ProvidedCredential,
    ) -> Result<(), CoreError> {
        Err(CoreError::RuntimeUnavailable(
            "fixture must not retain credentials".into(),
        ))
    }
}

fn binding_router() -> (Router, Arc<InMemorySandboxStore>) {
    binding_router_with_preparation(false)
}

fn binding_router_with_preparation(
    preparation_enabled: bool,
) -> (Router, Arc<InMemorySandboxStore>) {
    let store = Arc::new(InMemorySandboxStore::default());
    let profiles = Arc::new(InMemoryProfileStore::default());
    let resources = BindingResources {
        sandboxes: SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::SetupRequired),
        ),
        workspaces: WorkspaceService::new(store.clone(), profiles.clone()),
        agents: AgentService::new(
            store.clone(),
            profiles,
            Arc::new(NoRuntime),
            RuntimeCapabilities::new([RuntimeCapability::Conversation]),
        ),
    };
    let service = BindingService::new(
        store.clone(),
        resources,
        Arc::new(NoCredentialWrites),
        BindingPolicy {
            provider: AgentProvider::default(),
            supported_model_api: "responses".into(),
            bounds: ProfileCapacityBounds {
                min_cpu_millis: 250,
                max_cpu_millis: 8000,
                min_memory_mib: 512,
                max_memory_mib: 16384,
            },
            sandbox: Arc::new(SandboxPolicy::default()),
        },
    );
    let reset = binding_conversation_reset_router(service.clone(), true);
    let router = binding_router_with_native_tools_aliases_and_preparation(
        service,
        "https://gateway.example/mcp",
        &["https://alias.example/mcp".into()],
        preparation_enabled,
        false,
    )
    .unwrap()
    .merge(reset);
    (router, store)
}

fn binding_request(method: Method, path: &str, body: Option<Value>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
        .unwrap();
    request.extensions_mut().insert(Authorization::new([
        Capability::ManageGatewayRecords,
        Capability::ManageProviderBindings,
    ]));
    request
        .extensions_mut()
        .insert(AuthenticatedSubject(SubjectId::new("manager")));
    request
}

async fn binding_http(router: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn public_binding_routes_reject_alias_and_generation_before_effects() {
    let (router, store) = binding_router();
    let binding = "/api/v1/cmaeg/bindings/binding-one";
    let body = json!({
        "schema_version":1,"profile":{},"profile_digest":"unused","agent_key":"fixture-key",
        "tools":{"native_mcp_url":"https://foreign.example/mcp","nyxid_service_slug":"cmaeg"}
    });
    let mut invalid_key = body.clone();
    invalid_key["schema_version"] = 2.into();
    invalid_key["agent_key"] = "".into();
    let (status, refusal) = binding_http(
        &router,
        binding_request(Method::PUT, binding, Some(invalid_key)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refusal["detail"],
        "invalid binding request: invalid agent key"
    );

    let mut invalid_schema = body.clone();
    invalid_schema["schema_version"] = 2.into();
    let (status, refusal) = binding_http(
        &router,
        binding_request(Method::PUT, binding, Some(invalid_schema)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refusal["detail"],
        "invalid binding request: invalid binding schema or tools advertisement"
    );
    let (status, refusal) =
        binding_http(&router, binding_request(Method::PUT, binding, Some(body))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refusal["detail"],
        "invalid binding request: tools advertisement differs from the configured gateway"
    );

    let conversation = format!("{binding}/conversations/chat_one");
    let mut duplicate = binding_request(Method::PUT, &conversation, None);
    duplicate
        .headers_mut()
        .append("x-cma-binding-generation", "1".parse().unwrap());
    duplicate
        .headers_mut()
        .append("x-cma-binding-generation", "1".parse().unwrap());
    let (status, refused) = binding_http(&router, duplicate).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refused["detail"],
        "invalid binding request: invalid binding generation header"
    );
    let mut canonical = binding_request(Method::PUT, &conversation, None);
    canonical
        .headers_mut()
        .insert("x-cma-binding-generation", "1".parse().unwrap());
    let (status, refused) = binding_http(&router, canonical).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(refused["code"], "binding_not_found");
    assert!(store.binding("binding-one").await.unwrap().is_none());
}

#[test]
fn binding_reset_and_preparation_gates_preserve_exact_refusals() {
    assert_eq!(binding_operation_header(1, Some("key")), Ok("key"));
    assert_eq!(binding_operation_header(0, None), Err(()));
    assert_eq!(binding_operation_header(2, Some("key")), Err(()));
    assert_eq!(binding_operation_header(1, None), Ok(""));
    assert_eq!(
        binding_owner(true, "same"),
        BindingOwner::Organization("same")
    );
    assert_eq!(binding_owner(false, "same"), BindingOwner::Person("same"));
    assert_eq!(binding_reset_mode(true), BindingResetMode::Receipt);
    assert_eq!(binding_reset_mode(false), BindingResetMode::Reset);
    assert_eq!(
        binding_reset_result(Ok::<_, u8>(Some("receipt"))),
        Ok((200, Some("receipt")))
    );
    assert_eq!(
        binding_reset_result(Ok::<Option<&str>, u8>(None)),
        Ok((204, None))
    );
    assert_eq!(binding_reset_result(Err::<Option<&str>, _>(9)), Err(9));
    assert!(binding_preparation_version(1));
    assert!(!binding_preparation_version(0));
    assert!(!binding_preparation_version(2));
    assert_eq!(
        binding_preparation_admission(false, true, false),
        PreparationAdmission::Forbidden
    );
    assert_eq!(
        binding_preparation_admission(true, false, true),
        PreparationAdmission::Forbidden
    );
    assert_eq!(
        binding_preparation_admission(true, true, false),
        PreparationAdmission::Disabled
    );
    assert_eq!(
        binding_preparation_admission(true, true, true),
        PreparationAdmission::Allowed
    );
    assert!(binding_preparation_key(
        1,
        1,
        Some("expected"),
        Some("expected")
    ));
    assert!(!binding_preparation_key(
        1,
        2,
        Some("expected"),
        Some("expected")
    ));
    assert!(!binding_preparation_key(
        1,
        1,
        Some("expected"),
        Some("other")
    ));
    assert!(!binding_preparation_key(
        2,
        1,
        Some("expected"),
        Some("expected")
    ));
    assert!(binding_preparation_key(1, 1, None, None));
    assert!(!binding_preparation_key(1, 1, Some("expected"), None));
    assert_eq!(binding_inspection_advice(None::<&str>), (true, None));
    assert_eq!(
        binding_inspection_advice(Some("active turn")),
        (false, Some("active turn"))
    );
    assert_eq!(
        binding_preparation_fingerprint("receipt", Ok::<_, u8>("digest")),
        Ok(("receipt", "digest"))
    );
    assert_eq!(
        binding_preparation_fingerprint("receipt", Err::<&str, u8>(7)),
        Err(())
    );
}

#[tokio::test]
async fn public_binding_reset_and_preparation_require_exact_operation_header() {
    let (disabled, _) = binding_router_with_preparation(false);
    let base = "/api/v1/cmaeg/bindings/binding-one";
    let inspection = format!("{base}/preparation-inspections");
    let body = json!({"schema_version":2,"admission_id":"ordinary-event","target_id":"consumer-one",
        "request_hash":"a".repeat(64),"owner":"owner","admitted_at":1,"expires_at":600,"agent_key":""});
    let (status, refusal) = binding_http(
        &disabled,
        binding_request(Method::POST, &inspection, Some(body)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refusal["detail"],
        "invalid binding request: unsupported preparation version"
    );

    let intent = BindingPreparationIntent {
        version: 1,
        admission_id: "ordinary-event".into(),
        target_id: "consumer-one".into(),
        request_hash: "a".repeat(64),
        binding_id: "binding-one".into(),
        owner: SubjectId::new("owner"),
        manager: SubjectId::new("manager"),
        generation: 1,
        binding_revision: 1,
        binding_digest: "b".repeat(64),
        sandbox_digest: "c".repeat(64),
        workspace_digest: "d".repeat(64),
        admitted_at: 1,
        expires_at: 600,
    };
    let body = json!({"schema_version":1,"intent":intent,"agent_key":"fixture-key"});
    let prepare = format!("{base}/preparations");
    let mut forbidden = binding_request(Method::POST, &prepare, Some(body.clone()));
    forbidden.extensions_mut().insert(Authorization::none());
    let (status, refusal) = binding_http(&disabled, forbidden).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(refusal["code"], "forbidden");
    let (status, refusal) = binding_http(
        &disabled,
        binding_request(Method::POST, &prepare, Some(body.clone())),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(refusal["code"], "binding_unavailable");

    let (enabled, store) = binding_router_with_preparation(true);
    let mut wrong = binding_request(Method::POST, &prepare, Some(body.clone()));
    wrong
        .headers_mut()
        .insert("idempotency-key", "wrong".parse().unwrap());
    let (status, refusal) = binding_http(&enabled, wrong).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refusal["detail"],
        "invalid binding request: preparation requires its exact operation key"
    );
    let mut right = binding_request(Method::POST, &prepare, Some(body));
    right.headers_mut().insert(
        "idempotency-key",
        intent.operation_id().unwrap().parse().unwrap(),
    );
    assert_eq!(binding_http(&enabled, right).await.0, StatusCode::NOT_FOUND);

    let reset = format!("{base}/conversations/chat_one/resets");
    let body = json!({"expected_agent_id":"agent-one","owner":"owner","organization":false,
        "idempotency_binding_id":"binding-one","request_digest":"a".repeat(64),"receipt_only":true});
    let (status, refusal) =
        binding_http(&enabled, binding_request(Method::POST, &reset, Some(body))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refusal["detail"],
        "invalid binding request: one Idempotency-Key is required"
    );
    let transfer = format!("{base}/conversations/chat_one/profile-transfers");
    let body = json!({"destination_binding_id":"binding-two","expected_agent_id":"agent-one",
        "expected_generation":1,"expected_destination_generation":1,"expected_incarnation":1,
        "owner":"owner","organization":true,"request_digest":"a".repeat(64)});
    let mut duplicate = binding_request(Method::POST, &transfer, Some(body));
    duplicate
        .headers_mut()
        .append("idempotency-key", "key".parse().unwrap());
    duplicate
        .headers_mut()
        .append("idempotency-key", "key".parse().unwrap());
    let (status, refusal) = binding_http(&enabled, duplicate).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refusal["detail"],
        "invalid binding request: one Idempotency-Key is required"
    );
    assert!(store.binding("binding-one").await.unwrap().is_none());
}
