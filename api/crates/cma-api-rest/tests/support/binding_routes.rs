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
    rest::binding_router_with_native_tools_aliases_and_preparation, AuthenticatedSubject,
};
use layer2_core::{
    profiles::{store::InMemoryProfileStore, AgentProvider, ProfileCapacityBounds},
    sandbox::{
        binding::{
            BindingCredentialCustody, BindingPolicy, BindingResources, BindingService,
            BindingStore, ProvidedCredential,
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
    let router = binding_router_with_native_tools_aliases_and_preparation(
        service,
        "https://gateway.example/mcp",
        &["https://alias.example/mcp".into()],
        false,
        false,
    )
    .unwrap();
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
