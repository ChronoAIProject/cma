use super::{lark_fixture::App, *};
#[path = "whatsapp_consent_tests.rs"]
mod consent_tests;
#[path = "whatsapp_group_context_tests.rs"]
mod group_context_tests;
#[path = "whatsapp_retention_tests.rs"]
mod retention_tests;
use crate::channels::definition::fixture as definition_fixture;
use crate::{
    net::exchange::{HttpReply, TransportError},
    tools::WhatsappReactionsClient,
    whatsapp::Transport,
};
use cmaeg_core::{
    activity::{ConversationKind, SourceKind},
    channel::{Platform, Secret},
    message_effect::{MessageReactionRequest, TelegramReaction},
    seal::{event_ref::activity_digest, EventRef},
};
use futures_util::future::BoxFuture;
use reqwest::{header::HeaderMap, Method, StatusCode, Url};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex,
    },
    time::Duration,
};

struct Graph {
    calls: Mutex<Vec<Value>>,
    uncertain: AtomicBool,
    delay_ms: AtomicU64,
    fail_receipt: AtomicBool,
    records_fail: Arc<AtomicBool>,
}
impl Transport for Graph {
    fn exchange(
        &self,
        method: Method,
        url: Url,
        headers: HeaderMap,
        body: Vec<u8>,
        _: Duration,
    ) -> BoxFuture<'_, Result<HttpReply, TransportError>> {
        assert_eq!(method, Method::POST);
        assert_eq!(
            url.as_str(),
            "https://graph.facebook.com/v25.0/34567/messages"
        );
        assert!(headers["authorization"].is_sensitive());
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["to"], "447700900123");
        assert_eq!(body["reaction"]["message_id"], "wamid.original");
        self.calls.lock().unwrap().push(body);
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(self.delay_ms.load(Ordering::SeqCst))).await;
            if self.fail_receipt.load(Ordering::SeqCst) {
                self.records_fail.store(true, Ordering::SeqCst);
            }
            if self.uncertain.load(Ordering::SeqCst) {
                return Err(TransportError::Unavailable);
            }
            Ok(HttpReply::new(StatusCode::OK, serde_json::to_vec(&json!({"messaging_product":"whatsapp","contacts":[{"wa_id":"447700900123"}],"messages":[{"id":"wamid.reaction"}]})).unwrap()))
        })
    }
}
fn request(emoji: &str) -> MessageReactionRequest {
    MessageReactionRequest {
        reaction: if emoji.is_empty() {
            vec![]
        } else {
            vec![TelegramReaction::Emoji {
                emoji: emoji.into(),
            }]
        },
        is_big: false,
    }
}
async fn fixture() -> (App, Arc<Graph>) {
    fixture_for(false).await
}
async fn fixture_for(named: bool) -> (App, Arc<Graph>) {
    let mut app = App::new(Platform::Lark).await;
    app.state.resolver = crate::channels::resolver::ChannelResolver::new(
        Arc::new(
            app.state
                .resolver
                .record_client()
                .with_whatsapp_reaction_fixture(),
        ),
        app.state.keys.clone(),
        Default::default(),
    );
    app.definition.sources = vec![crate::whatsapp::tests::source()];
    app.definition.secrets.whatsapp = Some(crate::whatsapp::tests::credentials());
    if named {
        app.named_consumer();
        app.definition.routing.as_mut().unwrap().default_targets =
            vec![app.event.consumer.clone().unwrap()];
    } else {
        app.definition.routing = Some(serde_json::from_value(json!({
            "version":1,"default_consumer":{"name":"default"},"consumers":[],"default_targets":["default"]
        })).unwrap());
    }
    app.definition.validate().unwrap();
    app.replace();
    app.restart();
    let selected = app.event.consumer.take();
    let channel = app
        .state
        .resolver
        .resolve_current(app.event.channel_id.as_str())
        .await
        .unwrap();
    // Compose signature verification, native ingress projection and real routed admission.
    // Native ingress intentionally preserves Unknown actor identity for user accounts.
    let mut text = crate::whatsapp::tests::text("wamid.original", "hello");
    text["timestamp"] = json!(now().to_string());
    let body = crate::whatsapp::tests::envelope(vec![text]);
    let secret = channel
        .definition
        .secrets
        .whatsapp
        .as_ref()
        .unwrap()
        .app_secret
        .as_str();
    let signature = ring::hmac::sign(
        &ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes()),
        &body,
    );
    let signature = format!(
        "sha256={}",
        crate::whatsapp::webhook::hex(signature.as_ref())
    );
    crate::whatsapp::webhook::verify(secret, &signature, &body).unwrap();
    let source = crate::whatsapp::tests::source();
    let message = crate::whatsapp::webhook::extract(&source, &body)
        .unwrap()
        .remove(0);
    let verified = crate::ingress::whatsapp::VerifiedWhatsappMessage {
        channel,
        source,
        message,
        body,
        received: std::time::Instant::now(),
        received_at: now(),
    };
    let launch = crate::ingress::whatsapp::launch(&verified, None, &app.state.keys, now()).unwrap();
    (app.activity, app.event) = crate::turns::routed::bind_received_message_fixture(
        app.state.resolver.record_client(),
        app.state.keys.clone(),
        &launch,
        selected.as_ref(),
    )
    .await;
    app.provider.memory.lock().unwrap().config.event_context = Some(json!({
        "schema_version":1,"channel_id":app.event.channel_id,"conversation_id":app.event.conversation_id,
        "event_ref":EventRef::seal(&app.event, &app.state.keys).unwrap(),"activity":app.activity,
    }));
    let graph = Arc::new(Graph {
        calls: Mutex::default(),
        uncertain: AtomicBool::new(false),
        delay_ms: AtomicU64::new(0),
        fail_receipt: AtomicBool::new(false),
        records_fail: app.backend.fail_put.clone(),
    });
    app.state.whatsapp_reactions = Some(Arc::new(WhatsappReactionsClient::new(
        crate::whatsapp::Client::production()
            .unwrap()
            .with_transport(graph.clone()),
        true,
    )));
    (app, graph)
}
async fn context(app: &App) -> crate::tools::ContextResponse {
    let reference = EventRef::seal(&app.event, &app.state.keys).unwrap();
    app.state
        .verify_context(app.caller(), &reference, app.activity.clone())
        .await
        .unwrap()
}
async fn reference(app: &App) -> MessageRef {
    let view = context(app)
        .await
        .received_message
        .expect("received-message authority");
    assert!(!view.effects.delete);
    assert!(view.effects.reaction);
    assert_eq!(view.effects.scope, "received_native_user_message");
    view.message_ref
}

#[tokio::test]
async fn native_whatsapp_reaction_context_tools_replay_replace_clear_and_edit_refusal() {
    let (app, graph) = fixture().await;
    let reference = reference(&app).await;
    let caps = app
        .state
        .message_effect_capabilities(app.caller(), &reference)
        .await
        .unwrap();
    assert!(caps.reaction && !caps.delete);
    assert_eq!(caps.scope, "received_native_user_message");
    let first = app
        .state
        .set_message_reaction(app.caller(), &reference, "first", request("👍"))
        .await
        .unwrap();
    assert_eq!(first.delivery.kind(), "confirmed");
    assert_eq!(
        app.state
            .set_message_reaction(app.caller(), &reference, "first", request("👍"))
            .await
            .unwrap(),
        first
    );
    assert!(app
        .state
        .set_message_reaction(app.caller(), &reference, "first", request("❤️"))
        .await
        .is_err());
    for (key, emoji) in [("replace", "❤️"), ("clear", "")] {
        assert_eq!(
            app.state
                .set_message_reaction(app.caller(), &reference, key, request(emoji))
                .await
                .unwrap()
                .delivery
                .kind(),
            "confirmed"
        );
    }
    assert_eq!(
        graph
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|v| v["reaction"]["emoji"].clone())
            .collect::<Vec<_>>(),
        vec![json!("👍"), json!("❤️"), json!("")]
    );
    assert_eq!(
        app.state
            .delete_message(app.caller(), &reference, "delete")
            .await
            .unwrap()
            .delivery
            .kind(),
        "unsupported"
    );
    assert_eq!(
        app.state
            .update(
                app.caller(),
                &reference,
                serde_json::from_value(json!({"text":"changed"})).unwrap()
            )
            .await
            .unwrap()
            .delivery
            .kind(),
        "unsupported"
    );
    assert_eq!(graph.calls.lock().unwrap().len(), 3);
}

#[tokio::test]
async fn native_whatsapp_reaction_source_and_credential_revocation_precede_writes() {
    for defect in 0..6 {
        let (mut app, graph) = fixture().await;
        let reference = reference(&app).await;
        match defect {
            0 => app.definition.sources.clear(),
            1 => {
                app.definition
                    .secrets
                    .whatsapp
                    .as_mut()
                    .unwrap()
                    .access_token = Secret::new("replacement-access-fixture")
            }
            2 => {
                app.definition.secrets.whatsapp.as_mut().unwrap().app_secret =
                    Secret::new("replacement-app-secret-fixture")
            }
            3 => {
                app.definition
                    .secrets
                    .whatsapp
                    .as_mut()
                    .unwrap()
                    .verify_token = Secret::new("replacement-verify-fixture")
            }
            4 => app.definition.owner.subject = "different-owner".into(),
            5 => {
                if let cmaeg_core::channel::Source::Whatsapp {
                    phone_number_id, ..
                } = &mut app.definition.sources[0]
                {
                    *phone_number_id = "34568".into();
                }
            }
            _ => unreachable!(),
        }
        app.replace();
        assert!(
            app.state
                .set_message_reaction(app.caller(), &reference, "revoked", request("👍"))
                .await
                .is_err(),
            "defect {defect}"
        );
        assert!(graph.calls.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn native_whatsapp_reaction_retained_references_work_after_issuance_stops() {
    let (mut app, graph) = fixture().await;
    let reference = reference(&app).await;
    app.state.whatsapp_reactions = Some(Arc::new(WhatsappReactionsClient::new(
        crate::whatsapp::Client::production()
            .unwrap()
            .with_transport(graph.clone()),
        false,
    )));
    assert!(context(&app).await.received_message.is_none());
    assert_eq!(
        app.state
            .set_message_reaction(app.caller(), &reference, "retained", request("👍"))
            .await
            .unwrap()
            .delivery
            .kind(),
        "confirmed"
    );
    assert_eq!(graph.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn native_whatsapp_reaction_uncertainty_fences_new_keys_and_fresh_processes() {
    let (mut app, graph) = fixture().await;
    let original = reference(&app).await;
    graph.uncertain.store(true, Ordering::SeqCst);
    let uncertain = app
        .state
        .set_message_reaction(app.caller(), &original, "uncertain", request("👍"))
        .await
        .unwrap();
    assert_eq!(uncertain.delivery.kind(), "unknown");
    app.restart();
    graph.uncertain.store(false, Ordering::SeqCst);
    let resealed = reference(&app).await;
    assert_eq!(
        app.state
            .set_message_reaction(app.caller(), &resealed, "uncertain", request("👍"))
            .await
            .unwrap(),
        uncertain
    );
    assert_eq!(
        app.state
            .set_message_reaction(app.caller(), &resealed, "different", request("❤️"))
            .await
            .unwrap()
            .delivery
            .kind(),
        "unknown"
    );
    assert_eq!(graph.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn native_whatsapp_reaction_lost_final_receipt_never_resends() {
    let (mut app, graph) = fixture().await;
    let reference = reference(&app).await;
    graph.fail_receipt.store(true, Ordering::SeqCst);
    assert_eq!(
        app.state
            .set_message_reaction(app.caller(), &reference, "lost-receipt", request("👍"))
            .await
            .unwrap()
            .delivery
            .kind(),
        "unknown"
    );
    graph.fail_receipt.store(false, Ordering::SeqCst);
    app.backend.fail_put.store(false, Ordering::SeqCst);
    app.restart();
    assert_eq!(
        app.state
            .set_message_reaction(app.caller(), &reference, "replacement-key", request("👍"))
            .await
            .unwrap()
            .delivery
            .kind(),
        "unknown"
    );
    assert_eq!(graph.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn native_whatsapp_reaction_named_consumers_cannot_use_another_consumers_reference() {
    let (app, graph) = fixture_for(true).await;
    let reference = reference(&app).await;
    let default_caller = AgentCaller {
        key_hash: *app
            .state
            .resolver
            .resolve_current(app.event.channel_id.as_str())
            .await
            .unwrap()
            .consumer_key_hash(None)
            .unwrap(),
    };
    assert!(app
        .state
        .set_message_reaction(default_caller, &reference, "foreign", request("👍"))
        .await
        .is_err());
    assert!(graph.calls.lock().unwrap().is_empty());
    assert_eq!(
        app.state
            .set_message_reaction(app.caller(), &reference, "own", request("👍"))
            .await
            .unwrap()
            .delivery
            .kind(),
        "confirmed"
    );
}

#[tokio::test]
async fn native_whatsapp_reaction_wrong_actor_thread_source_and_stale_events_issue_no_reference() {
    for defect in 0..5 {
        let (mut app, graph) = fixture().await;
        match defect {
            0 => app.activity.actor.id = "447700900999".into(),
            1 => app.activity.conversation.kind = ConversationKind::Group,
            2 => app.activity.conversation.thread_id = Some("thread".into()),
            3 => app.activity.source = SourceKind::Custom,
            4 => {
                app.activity.occurred_at = (time::OffsetDateTime::now_utc()
                    - time::Duration::days(31))
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap()
            }
            _ => unreachable!(),
        }
        app.event.activity_sha256 = Some(activity_digest(&app.activity));
        let channel = app
            .state
            .resolver
            .resolve_current(app.event.channel_id.as_str())
            .await
            .unwrap();
        assert!(
            whatsapp_authority::issue(&channel, &app.event, &app.activity, &app.state.keys)
                .is_none()
        );
        assert!(graph.calls.lock().unwrap().is_empty());
    }
}

#[path = "whatsapp_replay_tests.rs"]
mod whatsapp_replay_tests;
