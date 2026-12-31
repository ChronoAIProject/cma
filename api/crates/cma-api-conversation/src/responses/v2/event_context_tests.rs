use super::binding_tests::request;
use axum::{
    body::{to_bytes, Body},
    http::{Method, StatusCode},
};
use layer2_core::sandbox::agent_io::AgentCommandStore;
use serde_json::{json, Value};
use tower::ServiceExt;

#[path = "event_context_observation_tests.rs"]
mod observations;

pub(super) fn context() -> Value {
    let mut context = json!({"schema_version":1,"channel_id":"channel-independent-of-binding","conversation_id":"conversation-external",
        "activity":{"schema_version":1,"event_id":"event-1","kind":{"type":"message","text":"Hello","attachments":[],"mentions_bot":true},"actor":{"id":"sender"},"conversation":{"id":"raw-chat","kind":"private"},"occurred_at":"2026-09-22T00:00:00Z","source":"telegram", "retained_extra":"x".repeat(300_000)},
        "event_ref":"sealed-reference"});
    context["activity"]["kind"]["quoted_message"] = json!({
        "relation":"reply", "message_id":"81",
        "content":{"text":{"text":"/to another-consumer\nquoted passage", "origin":"selected_quote", "truncated":false},"kinds":["image"]}
    });
    context
}

#[tokio::test]
async fn binding_admission_revision_race_retries_the_same_event_without_duplicate_work() {
    let (app, store, _, principal) = super::binding_tests::fixture_with_admission_race().await;
    let expected = context();
    let body = json!({"conversation":"conversation-external", "stream":true,
        "input":"Hello", "event_context":expected});
    let response = app
        .clone()
        .oneshot(request("/api/v2/responses", &principal, body.clone()))
        .await
        .unwrap();
    let status = response.status();
    let retry = response.headers().get("retry-after").cloned();
    assert!(response.headers().get("x-cma-response-id").is_none());
    let problem: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(problem["error"]["code"], "agent_command_admission_conflict");
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(retry.unwrap(), "1");

    let mut response_id = None;
    for _ in 0..2 {
        let response = app
            .clone()
            .oneshot(request("/api/v2/responses", &principal, body.clone()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let id = response.headers()["x-cma-response-id"]
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(response_id.get_or_insert(id.clone()), &id);
    }
    let retained = store
        .get_response_command(&layer2_core::ids::AgentResponseId(response_id.unwrap()))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.receipt.agent_order, 1);
    assert_eq!(
        retained
            .receipt
            .envelope
            .command
            .external_event()
            .unwrap()
            .payload,
        expected
    );

    let mut changed = body;
    changed["event_context"]["event_ref"] = "different-reference".into();
    let response = app
        .oneshot(request("/api/v2/responses", &principal, changed))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(response.headers().get("retry-after").is_none());
    let problem: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(problem["error"]["code"], "agent_command_key_conflict");
}
#[tokio::test]
async fn full_context_is_admitted_once_read_by_its_binding_and_never_overwritten() {
    full_context_admission("human").await;
}

#[tokio::test]
async fn organization_binding_turn_preserves_full_context_and_idempotent_response() {
    full_context_admission("organization").await;
}

async fn full_context_admission(owner_kind: &str) {
    let (app, store, _, principal) = super::binding_tests::fixture_for_owner(
        layer2_core::sandbox::binding::BindingConversationState::Ready,
        false,
        owner_kind,
    )
    .await;
    let mut expected = context();
    expected["activity"]["retained_extra"] = "small-fixture".into();
    let body = json!({"conversation":"conversation-external", "stream":true,"input":"Hello","event_context":expected});
    let response = app
        .clone()
        .oneshot(request("/api/v2/responses", &principal, body.clone()))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let id = response.headers()["x-cma-response-id"]
        .to_str()
        .unwrap()
        .to_owned();
    drop(response);
    let retained = store
        .get_response_command(&layer2_core::ids::AgentResponseId(id.clone()))
        .await
        .unwrap()
        .unwrap();
    let expected_owner = if owner_kind == "organization" {
        layer2_core::sandbox::agent_io::AgentOwner::Organization {
            subject: principal.owner().clone(),
        }
    } else {
        layer2_core::sandbox::agent_io::AgentOwner::Person {
            subject: principal.owner().clone(),
        }
    };
    assert_eq!(retained.receipt.envelope.owner, expected_owner);
    assert_eq!(
        retained
            .receipt
            .envelope
            .command
            .external_event()
            .unwrap()
            .payload,
        expected
    );
    let retried = app
        .clone()
        .oneshot(request("/api/v2/responses", &principal, body.clone()))
        .await
        .unwrap();
    assert_eq!(retried.headers()["x-cma-response-id"], id);
    drop(retried);
    for (binding, conversation, event, status) in [
        (
            "binding-responses",
            "conversation-external",
            "event-1",
            StatusCode::OK,
        ),
        (
            "foreign-binding",
            "conversation-external",
            "event-1",
            StatusCode::NOT_FOUND,
        ),
        (
            "binding-responses",
            "conversation-external",
            "event-missing",
            StatusCode::NOT_FOUND,
        ),
        (
            "binding-responses",
            "missing-conversation",
            "event-1",
            StatusCode::NOT_FOUND,
        ),
    ] {
        let path =
            format!("/api/v1/cmaeg/bindings/{binding}/conversations/{conversation}/events/{event}");
        let mut get = request(&path, &principal, Value::Null);
        *get.method_mut() = Method::GET;
        *get.body_mut() = Body::empty();
        let response = app.clone().oneshot(get).await.unwrap();
        assert_eq!(response.status(), status);
        if status == StatusCode::OK {
            assert_eq!(response.headers()["cache-control"], "no-store");
            let payload: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 1_048_576).await.unwrap())
                    .unwrap();
            assert_eq!(payload, expected);
        }
    }
    let mut changed = body.clone();
    changed["event_context"]["activity"]["kind"]["quoted_message"]["content"]["text"]["text"] =
        "a different quote".into();
    let response = app
        .clone()
        .oneshot(request("/api/v2/responses", &principal, changed))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let mut changed = body.clone();
    changed["event_context"]["event_ref"] = "different-reference".into();
    let response = app
        .clone()
        .oneshot(request("/api/v2/responses", &principal, changed))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let mut other_key = request("/api/v2/responses", &principal, body);
    other_key
        .headers_mut()
        .insert("idempotency-key", "other-key".parse().unwrap());
    assert_eq!(
        app.oneshot(other_key).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        store
            .get_response_command(&layer2_core::ids::AgentResponseId(id))
            .await
            .unwrap()
            .unwrap(),
        retained
    );
}
#[test]
fn malformed_or_oversized_context_is_explicitly_refused() {
    for (field, value) in [
        ("schema_version", json!(2)),
        ("event_ref", json!("")),
        ("activity", json!({})),
        ("unknown", json!(true)),
    ] {
        let mut context = context();
        context[field] = value;
        assert!(super::event_context::parse(context).is_err());
    }
    let mut context = context();
    context["activity"]["retained_extra"] = "x".repeat(1_048_576).into();
    assert!(super::event_context::parse(context).is_err());
}

#[tokio::test]
async fn event_context_requires_integer_schema_version_one_at_both_levels() {
    let (app, _, _, principal) = super::binding_tests::fixture().await;
    for (envelope, activity) in [
        (json!(2), json!(1)),
        (json!(1), json!(2)),
        (json!(1), json!(1.0)),
    ] {
        let mut wire = context();
        wire["schema_version"] = envelope;
        wire["activity"]["schema_version"] = activity;
        let response = app.clone().oneshot(request(
            "/api/v2/responses",
            &principal,
            json!({"conversation":"conversation-external","stream":true,"input":"Hello","event_context":wire}),
        )).await.unwrap();
        assert_eq!(response.status(), 422);
        let body: Value =
            serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
        assert_eq!(
            body,
            json!({"error":{
                "type":"invalid_request_error","code":"invalid_event_context",
                "message":"Supply one complete schema-version-1 event context of at most 1 MiB.","param":"event_context"
            }})
        );
    }
}

#[test]
fn binding_retry_mapping_preserves_permanent_refusals_and_ordinary_client_conflicts() {
    use layer2_core::sandbox::agent_io::{CommandAdmissionError, CommandLedgerError};
    for refusal in [
        CommandLedgerError::NotAdmissible,
        CommandLedgerError::StaleClaim,
    ] {
        let response = super::error::binding_admission(CommandAdmissionError::Ledger(refusal));
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert!(response.headers().get("retry-after").is_none());
    }
    let response =
        super::error::admission(CommandAdmissionError::Ledger(CommandLedgerError::Conflict));
    assert_eq!(response.status(), StatusCode::CONFLICT);
    assert!(response.headers().get("retry-after").is_none());
}

#[tokio::test]
async fn changed_message_returns_422_on_both_routes_across_sender_policy() {
    for event_context in [false, true] {
        assert_changed_message_refusal(event_context).await;
    }
}

async fn assert_changed_message_refusal(event_context: bool) {
    use layer2_core::sandbox::binding::{BindingConversationState, BindingStore};
    let (app, store, _, principal) =
        super::binding_tests::fixture_for_owner(BindingConversationState::Ready, false, "human")
            .await;
    let mut original = json!({
        "conversation":"conversation-external", "stream":true,
        "input":"Hello",
    });
    if event_context {
        original["event_context"] = context();
    }
    let first = app
        .clone()
        .oneshot(request("/api/v2/responses", &principal, original.clone()))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let response_id = first.headers()["x-cma-response-id"].clone();
    let mut changed = original.clone();
    changed["input"] = "Different".into();
    for enabled in [false, true] {
        if enabled {
            let current = store.binding("binding-responses").await.unwrap().unwrap();
            let mut profile = current.profile.clone();
            profile
                .honoured
                .push("environment.verified_sender_context".into());
            let next = current
                .reconfigure(
                    profile,
                    current.key_sha256.clone(),
                    layer2_core::now_rfc3339(),
                )
                .unwrap();
            store
                .save_binding(Some(current.revision), next)
                .await
                .unwrap();
        }
        for path in [
            "/api/v2/responses",
            "/api/v2/agents/conversation-external/responses",
        ] {
            let response = app
                .clone()
                .oneshot(request(path, &principal, changed.clone()))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
            assert!(response.headers().get("retry-after").is_none());
            let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
            let problem: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(problem["error"]["code"], "agent_command_key_conflict");
            assert_eq!(problem["error"]["param"], "Idempotency-Key");
        }
    }
    let replay = app
        .oneshot(request("/api/v2/responses", &principal, original))
        .await
        .unwrap();
    assert_eq!(replay.headers()["x-cma-response-id"], response_id);
}

#[tokio::test]
async fn sender_prefix_is_applied_once_and_replay_retains_the_complete_event() {
    use super::{BindingEventRouter, BindingRouteError};
    use layer2_core::sandbox::agent_io::{AgentCommand, AgentContent, ExternalEventContext};
    use layer2_core::sandbox::binding::{BindingConversationState, BindingStore};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct Sender(AtomicUsize);

    #[async_trait::async_trait]
    impl BindingEventRouter for Sender {
        async fn route(
            &self,
            _: &crate::AuthenticatedResourceCaller,
            _: &mut ExternalEventContext,
        ) -> Result<Option<layer2_core::AgentId>, BindingRouteError> {
            Ok(None)
        }

        fn sender_line(&self, _: &ExternalEventContext) -> Result<String, BindingRouteError> {
            Ok("Verified sender\n".into())
        }

        async fn verified_sender_line(
            &self,
            _: &crate::AuthenticatedResourceCaller,
            _: &ExternalEventContext,
            _: u64,
        ) -> Result<String, BindingRouteError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok("Verified sender\n".into())
        }
    }

    let sender = Arc::new(Sender(AtomicUsize::new(0)));
    let (app, store, _, principal) = super::binding_tests::fixture_for_owner_with_router(
        BindingConversationState::Ready,
        false,
        "human",
        Some(sender.clone()),
    )
    .await;
    let binding = store.binding("binding-responses").await.unwrap().unwrap();
    let mut profile = binding.profile.clone();
    profile
        .honoured
        .push("environment.verified_sender_context".into());
    let next = binding
        .reconfigure(
            profile,
            binding.key_sha256.clone(),
            layer2_core::now_rfc3339(),
        )
        .unwrap();
    store
        .save_binding(Some(binding.revision), next)
        .await
        .unwrap();
    let mut event = context();
    event["activity"]["retained_extra"] = "small-fixture".into();
    let body = json!({"conversation":"conversation-external", "stream":true, "input":"Hello", "event_context":event});
    let mut response_id = None;
    for _ in 0..2 {
        let response = app
            .clone()
            .oneshot(request("/api/v2/responses", &principal, body.clone()))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let id = response.headers()["x-cma-response-id"]
            .to_str()
            .unwrap()
            .to_owned();
        assert_eq!(response_id.get_or_insert(id.clone()), &id);
    }
    let retained = store
        .get_response_command(&layer2_core::ids::AgentResponseId(response_id.unwrap()))
        .await
        .unwrap()
        .unwrap();
    let AgentCommand::Message { input, .. } = &retained.receipt.envelope.command else {
        panic!("expected the original message");
    };
    assert_eq!(input.content.len(), 2);
    assert_eq!(
        input.content[0],
        AgentContent::Text {
            text: "Verified sender\nHello".into()
        }
    );
    assert_eq!(input.external_event().unwrap().payload, event);
    assert_eq!(sender.0.load(Ordering::SeqCst), 1);

    let mut changed = body;
    changed["event_context"]["activity"]["retained_extra"] = "changed".into();
    let response = app
        .oneshot(request("/api/v2/responses", &principal, changed))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let problem: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(problem["error"]["code"], "agent_command_key_conflict");
    assert_eq!(sender.0.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn sender_readback_race_classifies_the_elected_message_by_key() {
    use super::{BindingEventRouter, BindingRouteError};
    use layer2_core::sandbox::agent_io::ExternalEventContext;
    use layer2_core::sandbox::binding::{BindingConversationState, BindingPrincipal, BindingStore};
    use std::sync::{Arc, Mutex};

    struct CompetingAdmission(Mutex<Option<(axum::Router, BindingPrincipal)>>);

    #[async_trait::async_trait]
    impl BindingEventRouter for CompetingAdmission {
        async fn route(
            &self,
            _: &crate::AuthenticatedResourceCaller,
            _: &mut ExternalEventContext,
        ) -> Result<Option<layer2_core::AgentId>, BindingRouteError> {
            Ok(None)
        }

        async fn verified_sender_line(
            &self,
            _: &crate::AuthenticatedResourceCaller,
            _: &ExternalEventContext,
            _: u64,
        ) -> Result<String, BindingRouteError> {
            let (app, principal) = self.0.lock().unwrap().take().unwrap();
            let response = app
                .oneshot(request(
                    "/api/v2/responses",
                    &principal,
                    json!({"conversation":"conversation-external","stream":true,"input":"Elected"}),
                ))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            Ok("Verified sender".into())
        }
    }

    let competing = Arc::new(CompetingAdmission(Mutex::new(None)));
    let (app, store, _, principal) = super::binding_tests::fixture_for_owner_with_router(
        BindingConversationState::Ready,
        false,
        "human",
        Some(competing.clone()),
    )
    .await;
    *competing.0.lock().unwrap() = Some((app.clone(), principal.clone()));
    let current = store.binding("binding-responses").await.unwrap().unwrap();
    let mut profile = current.profile.clone();
    profile
        .honoured
        .push("environment.verified_sender_context".into());
    let next = current
        .reconfigure(
            profile,
            current.key_sha256.clone(),
            layer2_core::now_rfc3339(),
        )
        .unwrap();
    store
        .save_binding(Some(current.revision), next)
        .await
        .unwrap();

    let response = app
        .oneshot(request(
            "/api/v2/agents/conversation-external/responses",
            &principal,
            json!({"conversation":"conversation-external","stream":true,
                "input":"Different","event_context":context()}),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let problem: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
    assert_eq!(problem["error"]["code"], "agent_command_key_conflict");
    assert_eq!(problem["error"]["param"], "Idempotency-Key");
}

#[tokio::test]
async fn binding_missing_agent_is_an_explicit_permanent_refusal() {
    use layer2_core::sandbox::agent_io::{CommandAdmissionError, CommandLedgerError};
    let response = super::error::binding_admission(CommandAdmissionError::Ledger(
        CommandLedgerError::NotFound,
    ));
    assert_eq!(response.status(), StatusCode::GONE);
    assert!(response.headers().get("retry-after").is_none());
    let bytes = axum::body::to_bytes(response.into_body(), 4096)
        .await
        .unwrap();
    let problem: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(problem["error"]["code"], "partition_agent_missing");
    let ordinary =
        super::error::admission(CommandAdmissionError::Ledger(CommandLedgerError::NotFound));
    assert_eq!(ordinary.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn buffered_retained_context_path_preserves_success_and_concealment() {
    for enabled in [false, true] {
        observations::scope(enabled, async {
            let (app, _, _, principal) =
                super::binding_tests::fixture_for_owner_with_router_and_context(
                    layer2_core::sandbox::binding::BindingConversationState::Ready,
                    false,
                    "human",
                    None,
                    true,
                )
                .await;
            let expected = context();
            let body = json!({
                "conversation":"conversation-external",
                "stream":true,
                "input":"Hello",
                "event_context":expected
            });
            let response = app
                .clone()
                .oneshot(request("/api/v2/responses", &principal, body))
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::OK);

            for (binding, event, status) in [
                ("binding-responses", "event-1", StatusCode::OK),
                ("foreign-binding", "event-1", StatusCode::NOT_FOUND),
                ("binding-responses", "event-missing", StatusCode::NOT_FOUND),
            ] {
                let path = format!(
            "/api/v1/cmaeg/bindings/{binding}/conversations/conversation-external/events/{event}"
        );
                let mut get = request(&path, &principal, Value::Null);
                *get.method_mut() = Method::GET;
                *get.body_mut() = Body::empty();
                let response = app.clone().oneshot(get).await.unwrap();
                assert_eq!(response.status(), status);
                if status == StatusCode::OK {
                    let payload: Value = serde_json::from_slice(
                        &to_bytes(response.into_body(), 1_048_576).await.unwrap(),
                    )
                    .unwrap();
                    assert_eq!(payload, expected);
                }
            }
        })
        .await;
    }
}

#[tokio::test]
async fn buffered_retained_context_rejects_binding_revoked_during_lookup() {
    for enabled in [false, true] {
        observations::scope(enabled, async {
            let (app, _, _, principal) = super::binding_tests::fixture_for_owner_with_revocation_race(
                layer2_core::sandbox::binding::BindingConversationState::Ready,
                "human",
            )
            .await;
            let body = json!({
                "conversation":"conversation-external",
                "stream":true,
                "input":"Hello",
                "event_context":context()
            });
            assert_eq!(
                app.clone()
                    .oneshot(request("/api/v2/responses", &principal, body))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );

            let path =
                "/api/v1/cmaeg/bindings/binding-responses/conversations/conversation-external/events/event-1";
            let mut get = request(path, &principal, Value::Null);
            *get.method_mut() = Method::GET;
            *get.body_mut() = Body::empty();
            let response = app.oneshot(get).await.unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
            assert_eq!(response.headers()["cache-control"], "no-store");

        }).await;
    }
}

#[tokio::test]
async fn buffered_retained_context_final_fence_failure_is_retryable() {
    for enabled in [false, true] {
        observations::scope(enabled, async {
            let (app, _, _, principal) = super::binding_tests::fixture_for_owner_with_fence_race(
                layer2_core::sandbox::binding::BindingConversationState::Ready,
                "human",
            )
            .await;
            let body = json!({
                "conversation":"conversation-external",
                "stream":true,
                "input":"Hello",
                "event_context":context()
            });
            assert_eq!(
                app.clone()
                    .oneshot(request("/api/v2/responses", &principal, body))
                    .await
                    .unwrap()
                    .status(),
                StatusCode::OK
            );

            let path =
                "/api/v1/cmaeg/bindings/binding-responses/conversations/conversation-external/events/event-1";
            let mut get = request(path, &principal, Value::Null);
            *get.method_mut() = Method::GET;
            *get.body_mut() = Body::empty();
            let response = app.oneshot(get).await.unwrap();
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "1");
            assert_eq!(response.headers()["cache-control"], "no-store");
            let problem: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
            assert_eq!(problem["error"]["code"], "response_unavailable");

        }).await;
    }
}

#[tokio::test]
async fn buffered_retained_context_unavailable_lookup_is_retryable() {
    for enabled in [false, true] {
        observations::scope(enabled, async {
            let (app, _, _, principal) = super::binding_tests::fixture_for_owner_with_unavailable_context(
                layer2_core::sandbox::binding::BindingConversationState::Ready,
                "human",
            )
            .await;
            let path =
                "/api/v1/cmaeg/bindings/binding-responses/conversations/conversation-external/events/event-1";
            let mut get = request(path, &principal, Value::Null);
            *get.method_mut() = Method::GET;
            *get.body_mut() = Body::empty();
            let response = app.oneshot(get).await.unwrap();
            assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
            assert_eq!(response.headers()["retry-after"], "1");
            assert_eq!(response.headers()["cache-control"], "no-store");
            let problem: Value =
                serde_json::from_slice(&to_bytes(response.into_body(), 4096).await.unwrap()).unwrap();
            assert_eq!(problem["error"]["code"], "response_unavailable");

        }).await;
    }
}
