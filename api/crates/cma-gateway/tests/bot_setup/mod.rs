use axum::{
    body::Body, extract::State, http::StatusCode, response::Response, routing::get, Router,
};
use cma_gateway::bot_setup::{
    is_connection_notification, request_json, request_reply_target, require_admitted_binding,
    require_admitted_event, setup_input, ContextStore, EventVerifier,
};
use layer2_core::{
    bot_setups::{ExternalActor, SetupInput},
    bots::BotError,
    sandbox::agent_io::ExternalEventContext,
};
use serde_json::{json, Value};
use std::sync::Mutex;

#[tokio::test]
async fn setup_reply_target_uses_the_admitted_reference_and_decodes_the_wire_reply() {
    use axum::{extract::Path, http::HeaderMap, routing::post, Json};

    let app = Router::new().route(
        "/v1/events/{reference}/reply-target",
        post(
            |Path(reference): Path<String>, headers: HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(headers["authorization"], "Bearer fixture-credential");
                assert_eq!(body, json!({}));
                match reference.as_str() {
                    "event-ref" => (
                        StatusCode::OK,
                        Json(json!({"reply_target_ref": "reply-ref", "expires_at": 900})),
                    ),
                    "incomplete" => (StatusCode::OK, Json(json!({"reply_target_ref": "reply-ref"}))),
                    _ => (StatusCode::UNAUTHORIZED, Json(json!({}))),
                }
            },
        ),
    );
    let (base, server) = serve(app).await;
    let client = reqwest::Client::new();
    let target = request_reply_target(&client, &base, "event-ref", "fixture-credential")
        .await
        .unwrap();
    assert_eq!(target.reply_target_ref, "reply-ref");
    assert_eq!(target.expires_at, 900);
    assert!(matches!(
        request_reply_target(&client, &base, "incomplete", "fixture-credential").await,
        Err(BotError::Unavailable)
    ));
    assert!(matches!(
        request_reply_target(&client, &base, "refused", "fixture-credential").await,
        Err(BotError::Forbidden)
    ));
    server.abort();
}

#[test]
fn setup_admitted_event_requires_exact_retained_evidence() {
    let actor = ExternalActor {
        binding_id: "binding".into(),
        channel_id: "channel".into(),
        conversation_id: "conversation".into(),
        actor_id: "actor".into(),
        platform: "telegram".into(),
    };
    assert!(require_admitted_binding("binding", &actor, "binding").is_ok());
    for (configured, stored) in [("other", "binding"), ("binding", "other")] {
        assert!(matches!(
            require_admitted_binding(configured, &actor, stored),
            Err(BotError::Forbidden)
        ));
    }
    let foreign = ExternalActor {
        binding_id: "other".into(),
        ..actor.clone()
    };
    assert!(matches!(
        require_admitted_binding("binding", &foreign, "binding"),
        Err(BotError::Forbidden)
    ));

    let mut source = ExternalEventContext {
        provider_conversation_id: Some("provider-conversation".into()),
        source_id: "channel".into(),
        conversation_id: "conversation".into(),
        event_id: "event".into(),
        reference: "event-ref".into(),
        payload: json!({
            "activity": {
                "actor": {"id": "actor", "kind": "human"},
                "source": {"platform": "telegram"},
                "kind": {"type": "message"}
            }
        }),
    };
    let check = |source: &ExternalEventContext| {
        require_admitted_event(&actor, "event", "event-ref", source)
    };
    assert!(check(&source).is_ok());

    let mut mismatches: [ExternalEventContext; 7] = std::array::from_fn(|_| source.clone());
    mismatches[0].reference = "other-ref".into();
    mismatches[1].source_id = "other-channel".into();
    mismatches[2].conversation_id = "provider-conversation".into();
    mismatches[3].event_id = "other-event".into();
    mismatches[4].payload["activity"]["actor"]["id"] = json!("other-actor");
    mismatches[5].payload["activity"]["source"]["platform"] = json!("other-platform");
    mismatches[6].payload["activity"]["actor"]["id"] = json!(null);
    for mismatch in &mismatches {
        assert!(matches!(check(mismatch), Err(BotError::Forbidden)));
    }

    source.payload["activity"]["actor"]["kind"] = json!("system");
    assert!(matches!(check(&source), Err(BotError::Forbidden)));
    source.payload["activity"]["kind"] =
        json!({"type": "event", "ce": {"type": "gateway.connection.ready"}});
    assert!(check(&source).is_ok());
    source.payload["activity"]["kind"]["ce"]["type"] = json!("gateway.connection.ready ");
    assert!(matches!(check(&source), Err(BotError::Forbidden)));
}

#[tokio::test]
async fn setup_transport_enforces_status_and_exact_stream_budget() {
    let payload = format!("\"{}\"", "x".repeat(1_048_574));
    let app = Router::new()
        .route(
            "/exact",
            get({
                let payload = payload.clone();
                move || async move { payload }
            }),
        )
        .route(
            "/oversized",
            get(move || async move { format!("{payload} ") }),
        )
        .route("/malformed", get(|| async { "{" }))
        .route(
            "/unauthorized",
            get(|| async { (StatusCode::UNAUTHORIZED, "bad JSON") }),
        )
        .route(
            "/forbidden",
            get(|| async { (StatusCode::FORBIDDEN, "bad JSON") }),
        )
        .route("/missing", get(|| async { (StatusCode::NOT_FOUND, "{}") }));
    let (base, server) = serve(app).await;
    let client = reqwest::Client::new();
    let fetch = |path| request_json(client.get(format!("{base}/{path}")));
    let body = fetch("exact").await.unwrap();
    assert_eq!(body.as_str().unwrap().len(), 1_048_574);
    assert!(matches!(
        fetch("oversized").await,
        Err(BotError::Unavailable)
    ));
    assert!(matches!(
        fetch("malformed").await,
        Err(BotError::Unavailable)
    ));
    assert!(matches!(
        fetch("unauthorized").await,
        Err(BotError::Forbidden)
    ));
    assert!(matches!(fetch("forbidden").await, Err(BotError::Forbidden)));
    assert!(matches!(fetch("missing").await, Err(BotError::Unavailable)));
    server.abort();
}

#[test]
fn setup_notification_and_consent_use_exact_wire_values() {
    let mut event = json!({"actor":{"kind":"system"},"kind":{"type":"event","ce":{"type":"gateway.connection.ready"}}});
    assert!(is_connection_notification(&event));
    event["actor"]["kind"] = json!("human");
    assert!(!is_connection_notification(&event));
    event["actor"]["kind"] = json!("system");
    event["kind"]["ce"]["type"] = json!("gateway.connection.ready ");
    assert!(!is_connection_notification(&event));
    assert!(matches!(
        setup_input(&json!({"type":"command","name":"create","args":"  one  "})),
        Ok(SetupInput::Text(text)) if text == "/create   one"
    ));
    assert!(matches!(
        setup_input(&json!({"type":"message","text":"  one  "})),
        Ok(SetupInput::Text(text)) if text == "  one  "
    ));
    assert!(matches!(
        setup_input(&json!({"type":"message","text":null})),
        Ok(SetupInput::Text(text)) if text.is_empty()
    ));
    assert!(matches!(
        setup_input(&json!({"type":"interaction","block_id":"block","action_id":"action"})),
        Ok(SetupInput::Interaction { block_id, action_id }) if block_id == "block" && action_id == "action"
    ));
    assert!(matches!(
        setup_input(&json!({"type":"event","text":"start"})),
        Ok(SetupInput::Notification)
    ));
    assert!(matches!(
        setup_input(&json!({"type":"command","args":"start"})),
        Err(BotError::Forbidden)
    ));
    assert!(matches!(
        setup_input(&json!({"type":"interaction","block_id":"block"})),
        Err(BotError::Forbidden)
    ));
    assert!(
        matches!(setup_input(&json!({"type":"MESSAGE","text":"start"})), Err(BotError::Invalid(text)) if text == "This event cannot configure a Bot.")
    );
}

#[derive(Clone)]
struct Context(Value);

#[derive(Default)]
struct Retained(Mutex<Vec<RetainedRow>>);

type RetainedRow = (String, String, String, i64, Value);

#[async_trait::async_trait]
impl ContextStore for Retained {
    async fn retain(
        &self,
        binding: &str,
        conversation: &str,
        event: &str,
        expires_at: i64,
        context: &Value,
    ) -> Result<(), BotError> {
        self.0.lock().unwrap().push((
            binding.into(),
            conversation.into(),
            event.into(),
            expires_at,
            context.clone(),
        ));
        Ok(())
    }

    async fn get(&self, _: &str, _: &str, _: &str) -> Result<Option<Value>, BotError> {
        panic!("setup verification does not read retained context")
    }
}

#[tokio::test]
async fn setup_event_verification_preserves_scope_precedence_and_retained_snapshot() {
    let mut context = json!({
        "channel_id":"fixture-channel","provider_binding_id":"fixture-binding",
        "conversation_id":"fixture-conversation","event_id":"fixture-event",
        "source":{"platform":"telegram"},"activity_verified":true,"expires_at":1234,
        "activity":{"actor":{"kind":"human","id":"fixture-actor"},
            "conversation":{"kind":"private"},"kind":{"type":"message","text":"verified text"},
            "occurred_at":"2025-01-02T03:04:05Z"}
    });
    let live = Context(context.clone());
    let response = |value: Value| async move {
        Response::builder()
            .header("content-type", "application/json")
            .body(Body::from(value.to_string()))
            .unwrap()
    };
    let app = Router::new()
        .route(
            "/v1/events/cmaeg1.ev.fixture/context",
            get(move |State(context): State<Context>| response(context.0))
                .post(move |State(context): State<Context>| response(context.0)),
        )
        .route(
            "/v1/events/cmaeg1.ev.forbidden/context",
            get({
                context["activity"]["actor"]["kind"] = json!("system");
                context["activity"]["actor"]["id"] = json!("");
                context["activity"]["conversation"]["kind"] = json!("group");
                let invalid = context.clone();
                move || response(invalid.clone())
            }),
        )
        .route(
            "/v1/events/cmaeg1.ev.group/context",
            get({
                context["activity"]["actor"]["kind"] = json!("human");
                context["activity"]["actor"]["id"] = json!("fixture-actor");
                let group = context.clone();
                move || response(group.clone())
            }),
        )
        .route(
            "/v1/events/cmaeg1.ev.platform/context",
            get({
                context["source"]["platform"] = json!("é".repeat(17));
                let wrong_platform = context.clone();
                move || response(wrong_platform.clone())
            }),
        )
        .route(
            "/v1/events/cmaeg1.ev.notification/context",
            get({
                let mut notification = live.0.clone();
                notification["activity"]["actor"]["kind"] = json!("system");
                notification["activity"]["kind"] =
                    json!({"type":"event","ce":{"type":"gateway.connection.ready"}});
                move || response(notification.clone())
            }),
        )
        .route(
            "/v1/events/cmaeg1.ev.wrong-actor/context",
            get({
                let mut notification = live.0.clone();
                notification["activity"]["actor"]["kind"] = json!("bot");
                notification["activity"]["kind"] =
                    json!({"type":"event","ce":{"type":"gateway.connection.ready"}});
                move || response(notification.clone())
            }),
        )
        .with_state(live);
    let (base, server) = serve(app).await;
    let contexts = Retained::default();
    let client = reqwest::Client::new();
    let verifier = EventVerifier {
        http: &client,
        gateway: &base,
        binding: "fixture-binding",
        contexts: &contexts,
    };
    let supplied = json!({"different":"submitted representation"});
    let event = verifier
        .verify(
            "fixture-binding",
            "fixture-key",
            "cmaeg1.ev.fixture",
            Some(&supplied),
        )
        .await
        .unwrap();
    assert_eq!(event.actor.binding_id, "fixture-binding");
    assert_eq!(event.actor.channel_id, "fixture-channel");
    assert_eq!(event.actor.conversation_id, "fixture-conversation");
    assert_eq!(event.actor.actor_id, "fixture-actor");
    assert_eq!(event.actor.platform, "telegram");
    assert_eq!(event.event_id, "fixture-event");
    assert_eq!(event.occurred_at, "2025-01-02T03:04:05Z");
    assert!(matches!(event.input, SetupInput::Text(text) if text == "verified text"));

    let notification = verifier
        .verify(
            "fixture-binding",
            "fixture-key",
            "cmaeg1.ev.notification",
            None,
        )
        .await
        .unwrap();
    assert_eq!(notification.actor.actor_id, "fixture-actor");
    assert!(matches!(notification.input, SetupInput::Notification));
    for (binding, reference) in [
        ("other-binding", "cmaeg1.ev.fixture"),
        ("fixture-binding", "cmaeg1.ev.wrong-actor"),
        ("fixture-binding", "wrong-prefix"),
        ("fixture-binding", "cmaeg1.ev.é"),
        ("fixture-binding", "cmaeg1.ev.forbidden"),
        ("fixture-binding", "cmaeg1.ev.platform"),
    ] {
        assert!(matches!(
            verifier
                .verify(binding, "fixture-key", reference, None)
                .await,
            Err(BotError::Forbidden)
        ));
    }
    assert!(matches!(
        verifier.verify("fixture-binding", "fixture-key", "cmaeg1.ev.group", None).await,
        Err(BotError::Invalid(message)) if message == "Open a private conversation with Bot Father to create a Bot."
    ));
    assert_eq!(
        contexts.0.lock().unwrap().as_slice(),
        &[(
            "fixture-binding".into(),
            "fixture-conversation".into(),
            "fixture-event".into(),
            1234,
            json!({"schema_version":1,"channel_id":"fixture-channel","conversation_id":"fixture-conversation",
            "activity":supplied,"event_ref":"cmaeg1.ev.fixture"})
        )]
    );
    server.abort();
}

async fn serve(app: Router) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{address}"), server)
}

#[test]
fn setup_configuration_preserves_profile_and_managed_access_precedence() {
    use cma_gateway::bot_setup::validate_configuration;
    use layer2_core::{
        bot_setups::SetupConfiguration,
        profiles::{ModelAccess, ProfileCapacityBounds},
    };

    let bounds = ProfileCapacityBounds {
        min_cpu_millis: 500,
        max_cpu_millis: 2000,
        min_memory_mib: 1024,
        max_memory_mib: 4096,
    };
    let mut configuration: SetupConfiguration = serde_json::from_value(json!({
        "agent":{"model":"fixture","thinking_effort":"medium","permission_level":"guarded","skills":[],"system_prompt":""},
        "workspace":{"location":{"type":"directory","name":"work"},"name":"work","setup_commands":[],"agent_profiles":[]},
        "sandbox":{"cpu_millis":1000,"memory_mib":2048,"nyxid_services":[],"agent_provider":"codex","model_access":"chronoai_managed","max_workspaces":1,"max_agents_per_workspace":1,"workspace_profiles":[],"software_install_commands":[],"environment_variables":[]},
        "availability":{"warmup_enabled":false,"warmup_count":1,"always_keep_alive":false}
    })).unwrap();
    assert!(validate_configuration(&configuration, bounds).is_ok());
    configuration.sandbox.model_access = ModelAccess::OwnCredentials;
    configuration.sandbox.workspace_profiles.push(
        serde_json::from_value(json!({
            "id":"fixture-workspace",
            "revision":1,
        }))
        .unwrap(),
    );
    assert!(matches!(
        validate_configuration(&configuration, bounds),
        Err(BotError::Invalid(reason)) if reason == "Bot setup currently requires managed model access."
    ));
    configuration.sandbox.model_access = ModelAccess::ChronoaiManaged;
    assert!(matches!(
        validate_configuration(&configuration, bounds),
        Err(BotError::Invalid(reason)) if reason == "Configure the Agent, Workspace and Sandbox in this setup; embedded references to other profiles are not accepted."
    ));
    configuration.sandbox.cpu_millis = 499;
    assert!(matches!(
        validate_configuration(&configuration, bounds),
        Err(BotError::Invalid(reason)) if reason.contains("cpu_millis")
    ));
}

#[tokio::test]
async fn setup_defaults_read_the_pinned_revisions_and_clear_nested_profiles() {
    use cma_gateway::bot_setup::default_configuration;
    use layer2_core::{
        profiles::{
            store::{
                AgentProfileStore, InMemoryProfileStore, SandboxProfileStore, WorkspaceProfileStore,
            },
            AgentProfile, ProfileCapacityBounds, PublicValueTestScanner, SandboxProfile, WorkspaceProfile,
        },
        PlatformDefaults,
    };

    let defaults = PlatformDefaults::default();
    let bounds = ProfileCapacityBounds {
        min_cpu_millis: 500,
        max_cpu_millis: 2000,
        min_memory_mib: 1024,
        max_memory_mib: 4096,
    };
    let store = InMemoryProfileStore::default();
    assert!(matches!(
        default_configuration(&defaults, &store, bounds).await,
        Err(BotError::Unavailable)
    ));

    const NOW: &str = "2026-12-30T00:00:00Z";
    let row = |id: &str, draft: Value| {
        json!({"id": id, "owner":"owner", "name":"Fixture", "description":"",
            "visibility":"private", "draft":draft, "draft_version":1,
            "created_at":NOW, "updated_at":NOW})
    };
    let agent: AgentProfile = serde_json::from_value(row(defaults.agent_profile.id.as_str(), json!({
        "model":"fixture", "thinking_effort":"medium", "permission_level":"guarded", "skills":[], "system_prompt":""
    }))).unwrap();
    store.create_agent_profile(agent.clone()).await.unwrap();
    store
        .publish_agent_profile(&agent.id, 1, NOW.into())
        .await
        .unwrap();
    let workspace: WorkspaceProfile = serde_json::from_value(row(
        defaults.workspace_profile.id.as_str(),
        json!({
            "location":{"type":"directory", "name":"work"}, "name":"Work", "setup_commands":[],
            "agent_profiles":[&defaults.agent_profile]
        }),
    ))
    .unwrap();
    store
        .create_workspace_profile(workspace.clone())
        .await
        .unwrap();
    store
        .publish_workspace_profile(&workspace.id, 1, NOW.into())
        .await
        .unwrap();
    let sandbox: SandboxProfile = serde_json::from_value(row(defaults.sandbox_profile.id.as_str(), json!({
        "cpu_millis":1000, "memory_mib":2048, "nyxid_services":[], "agent_provider":"codex",
        "model_access":"chronoai_managed", "max_workspaces":1, "max_agents_per_workspace":1,
        "workspace_profiles":[&defaults.workspace_profile], "software_install_commands":[], "environment_variables":[]
    }))).unwrap();
    store.create_sandbox_profile(sandbox.clone()).await.unwrap();
    store
        .publish_sandbox_profile(&sandbox.id, 1, NOW.into(), bounds, &PublicValueTestScanner([]))
        .await
        .unwrap();

    let configured = default_configuration(&defaults, &store, bounds)
        .await
        .unwrap();
    assert_eq!(configured.agent.model.as_deref(), Some("fixture"));
    assert_eq!(configured.workspace.name, "Work");
    assert_eq!(configured.sandbox.cpu_millis, 1000);
    assert!(configured.workspace.agent_profiles.is_empty());
    assert!(configured.sandbox.workspace_profiles.is_empty());
    assert_eq!(configured.availability, Default::default());

    let mut missing = defaults;
    missing.workspace_profile.revision = 2;
    assert!(matches!(
        default_configuration(&missing, &store, bounds).await,
        Err(BotError::Unavailable)
    ));
}

#[test]
fn bot_context_expiry_requires_exact_future_milliseconds() {
    use cma_gateway::bot_setup::context_store::context_expiry;

    assert_eq!(context_expiry(2, 1_999), Ok(2_000));
    assert_eq!(context_expiry(2, 2_000), Err(BotError::Forbidden));
    assert_eq!(context_expiry(2, 2_001), Err(BotError::Forbidden));
    assert_eq!(context_expiry(i64::MAX, 0), Err(BotError::Forbidden));
    assert_eq!(context_expiry(i64::MIN, 0), Err(BotError::Forbidden));
}

#[test]
fn bot_context_redelivery_preserves_immutable_fields() {
    use cma_gateway::bot_setup::context_store::same_redelivery;

    let retained = serde_json::json!({
        "channel_id": "channel-one",
        "conversation_id": "chat-one",
        "event_ref": "first",
        "activity": {"event_id": "event-one", "actor": {"kind": "human"}},
    });
    let mut offered = retained.clone();
    offered["event_ref"] = serde_json::json!("new");
    assert!(same_redelivery(&retained, &offered));

    offered["activity"]["actor"]["kind"] = serde_json::json!("bot");
    assert!(!same_redelivery(&retained, &offered));
    offered = retained.clone();
    offered["conversation_id"] = serde_json::json!("chat-two");
    assert!(!same_redelivery(&retained, &offered));
    offered = retained.clone();
    offered["channel_id"] = serde_json::json!("channel-two");
    assert!(!same_redelivery(&retained, &offered));
}

#[test]
fn bot_context_payload_requires_exact_retained_evidence() {
    use cma_gateway::bot_setup::context_store::read_context_payload;

    let original = serde_json::json!({
        "expires_at": 2000,
        "context": {
            "conversation_id": "chat-one",
            "activity": {"event_id": "event-one"},
        },
    });
    assert_eq!(
        read_context_payload(&original, 2000, "chat-one", "event-one"),
        Ok(original["context"].clone()),
    );
    for (expires_at, conversation, event) in [
        (2001, "chat-one", "event-one"),
        (2000, "chat-two", "event-one"),
        (2000, "chat-one", "event-two"),
    ] {
        assert_eq!(
            read_context_payload(&original, expires_at, conversation, event),
            Err(BotError::Unavailable),
        );
    }
    let mut wrong_kind = original;
    wrong_kind["context"]["activity"]["event_id"] = serde_json::json!(2);
    assert_eq!(
        read_context_payload(&wrong_kind, 2000, "chat-one", "event-one"),
        Err(BotError::Unavailable),
    );
}

#[test]
fn bot_context_store_pins_ttl_schema_and_identity() {
    use cma_gateway::bot_setup::context_store::{context_index, context_row_matches};

    let index = context_index();
    assert_eq!(index.keys, mongodb::bson::doc! {"expires_at":1});
    assert_eq!(
        index.options.unwrap().expire_after,
        Some(std::time::Duration::ZERO),
    );
    assert_eq!(context_row_matches(1, 1, "first", "first"), Ok(()));
    assert_eq!(
        context_row_matches(2, 1, "first", "first"),
        Err(BotError::Unavailable)
    );
    assert_eq!(
        context_row_matches(1, 1, "second", "first"),
        Err(BotError::Unavailable)
    );
}

#[test]
fn bot_setup_continuation_prefix_is_exact() {
    use cma_gateway::bot_setup::events::is_continuation_reference;

    assert!(is_continuation_reference("cma1.cont."));
    assert!(is_continuation_reference("cma1.cont.grant.notification"));
    for fresh in [
        "",
        "cma1.cont",
        "cma1.continuation.grant",
        "cma1.Cont.grant",
        "other.cma1.cont.grant",
        "cma1.conté.grant",
    ] {
        assert!(!is_continuation_reference(fresh));
    }
}

#[test]
fn bot_setup_continuation_requires_exact_binding() {
    use cma_gateway::bot_setup::events::continuation_matches_binding;

    assert!(continuation_matches_binding("first", "first", "first"));
    assert!(!continuation_matches_binding("other", "first", "first"));
    assert!(!continuation_matches_binding("first", "other", "first"));
    assert!(!continuation_matches_binding("first", "first", "other"));
}

#[test]
fn bot_setup_continuation_preserves_original_event_and_route() {
    use cma_auth::actor_links::ActorLinkOrigin;
    use cma_gateway::bot_setup::events::{event_actor, replay_continuation_event};
    use layer2_core::{
        sandbox::binding::{BindingConversation, BindingConversationState},
        AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
    };

    let actor = ExternalActor {
        binding_id: "binding-one".into(),
        channel_id: "channel-one".into(),
        conversation_id: "chat-one".into(),
        actor_id: "actor-one".into(),
        platform: "telegram".into(),
    };
    let identity = event_actor(&actor);
    assert_eq!(identity.binding_id, "binding-one");
    assert_eq!(identity.channel_id, "channel-one");
    assert_eq!(identity.conversation_id, "chat-one");
    assert_eq!(identity.actor_id, "actor-one");
    assert_eq!(identity.platform, "telegram");

    let at = "2026-09-22T07:04:02Z";
    let original = ExternalEventContext {
        provider_conversation_id: Some("retained-provider-chat".into()),
        source_id: "channel-one".into(),
        conversation_id: "chat-one".into(),
        event_id: "event-one".into(),
        reference: "original-event-reference".into(),
        payload: json!({
            "activity": {
                "occurred_at": at,
                "kind": {"type": "message", "text": "  retain these words  "},
            }
        }),
    };
    let conversation = BindingConversation {
        binding_id: actor.binding_id.clone(),
        profile_transfer: None,
        borrowed: false,
        generation: 4,
        conversation_id: "retained-provider-chat".into(),
        owner: SubjectId::new("owner"),
        sandbox_id: SandboxId("sandbox-one".into()),
        workspace_id: WorkspaceId("workspace-one".into()),
        agent_id: AgentId("agent-one".into()),
        worktree_id: WorktreeId("worktree-one".into()),
        state: BindingConversationState::Ready,
        created_at: at.into(),
        updated_at: at.into(),
        revision: 1,
    };
    let origin = ActorLinkOrigin {
        binding_generation: 4,
        provider_conversation_id: conversation.conversation_id.clone(),
        agent_id: conversation.agent_id.clone(),
        worktree_id: conversation.worktree_id.clone(),
        source_event: original.clone(),
        reply_target_ref: "retained-reply".into(),
        reply_expires_at: 7,
    };
    let replay =
        replay_continuation_event(actor.clone(), 4, &conversation, original.clone(), &origin)
            .unwrap();
    assert_eq!(replay.actor, actor);
    assert_eq!(replay.event_id, "event-one");
    assert_eq!(replay.reference, "original-event-reference");
    assert_eq!(replay.occurred_at, at);
    assert!(matches!(
        replay.input,
        SetupInput::Text(words) if words == "  retain these words  "
    ));

    let changed_routes = [
        BindingConversation {
            agent_id: AgentId("other".into()),
            ..conversation.clone()
        },
        BindingConversation {
            worktree_id: WorktreeId("other".into()),
            ..conversation.clone()
        },
        BindingConversation {
            conversation_id: "other".into(),
            ..conversation.clone()
        },
    ];
    for changed in &changed_routes {
        assert!(matches!(
            replay_continuation_event(actor.clone(), 4, changed, original.clone(), &origin),
            Err(BotError::Forbidden)
        ));
    }
    assert!(matches!(
        replay_continuation_event(actor.clone(), 3, &conversation, original.clone(), &origin),
        Err(BotError::Forbidden)
    ));
    for changed in [
        ExternalEventContext {
            provider_conversation_id: None,
            ..original.clone()
        },
        ExternalEventContext {
            source_id: "other".into(),
            ..original.clone()
        },
        ExternalEventContext {
            conversation_id: "other".into(),
            ..original.clone()
        },
        ExternalEventContext {
            event_id: "other".into(),
            ..original.clone()
        },
        ExternalEventContext {
            reference: "other".into(),
            ..original.clone()
        },
    ] {
        assert!(matches!(
            replay_continuation_event(actor.clone(), 4, &conversation, changed, &origin),
            Err(BotError::Forbidden)
        ));
    }
    let mut missing_timestamp = original.clone();
    missing_timestamp.payload["activity"]["occurred_at"] = json!(null);
    let origin_without_timestamp = ActorLinkOrigin {
        source_event: missing_timestamp.clone(),
        ..origin.clone()
    };
    assert!(matches!(
        replay_continuation_event(
            actor.clone(),
            4,
            &conversation,
            missing_timestamp,
            &origin_without_timestamp
        ),
        Err(BotError::Forbidden)
    ));
    let mut changed = original.clone();
    changed.payload["activity"]["kind"]["text"] = json!("rewritten");
    assert!(matches!(
        replay_continuation_event(actor, 4, &conversation, changed, &origin),
        Err(BotError::Forbidden)
    ));
}

#[tokio::test]
async fn continuation_delivery_requires_the_exact_confirmed_receipt() {
    use axum::{extract::Path, http::HeaderMap, routing::post, Json};
    use cma_gateway::bot_setup::deliver_continuation_reply;
    use std::sync::Arc;

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let confirmed = json!({
        "message_ref": "first-reply",
        "delivery": {"outcome": "confirmed", "detail": "retained"},
        "rendering": {"parts": ["first", "second"]},
    });
    let receipt = Arc::new(Mutex::new(confirmed.clone()));
    let app = Router::new()
        .route(
            "/v1/reply-targets/{target}/messages",
            post(
                |State(reply): State<Arc<Mutex<Value>>>,
                 Path(target): Path<String>,
                 headers: HeaderMap,
                 Json(body): Json<Value>| async move {
                    assert_eq!(target, "reply-fixture");
                    assert_eq!(headers["authorization"], "Bearer fixture-credential");
                    assert_eq!(
                        headers["idempotency-key"],
                        "actor-login:notification-fixture"
                    );
                    assert_eq!(body, json!({"text": "One answer\n\nSecond part."}));
                    Json(reply.lock().unwrap().clone())
                },
            ),
        )
        .with_state(receipt.clone());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let http = reqwest::Client::new();
    let deliver = || {
        deliver_continuation_reply(
            &http,
            &base,
            "reply-fixture",
            "fixture-credential",
            "notification-fixture",
            "One answer\n\nSecond part.",
        )
    };
    assert_eq!(
        deliver().await.unwrap(),
        layer2_core::profiles::content_digest(&confirmed).unwrap()
    );
    for invalid in [
        json!({"outcome": "confirmed"}),
        json!({"delivery": {"outcome": "Confirmed"}}),
        json!({"delivery": {"outcome": "confirmed "}}),
        json!({"delivery": {"outcome": true}}),
        json!({"delivery": {"result": "confirmed"}}),
        json!({"delivery": {"outcome": "pending"}}),
    ] {
        *receipt.lock().unwrap() = invalid;
        assert_eq!(deliver().await, Err(BotError::Unavailable));
    }
    server.abort();
}
