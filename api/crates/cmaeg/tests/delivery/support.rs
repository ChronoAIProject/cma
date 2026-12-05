use super::{
    fake_nyxid_reply::{FakeReply, Reply},
    fake_provider::{FakeProvider, FakeProviderConfig},
    relay_support::{Envelope, Fixture},
};
use crate::routed_harness::{compose_test_routed, RoutedHarness, RoutedTestDeps};
use cmaeg::{
    delivery::{
        engine::DeliveryEngine,
        intents::{DeliveryCommand, IntentReceipt, ReplySource},
        relay_client::RelayClient,
        router::ShardedScheduler,
    },
    http,
    ingress::{launch::LaunchRequest, IngressState},
    interactions::InteractionStore,
    providers::{ProviderClient, ProviderRegistry},
    records::RecordClient,
    tools::ToolsState,
    turns::{
        observer::{ActivityObserver, NoopObserver},
        outcomes::TurnOutcome,
        TurnTracker,
    },
    DeliveryConfig,
};
use cmaeg_core::{message::OutboundMessage, seal::EventRefPayload};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, oneshot},
    task::JoinHandle,
};
pub struct App {
    pub fake: FakeReply,
    pub fixture: Fixture,
    pub provider: FakeProvider,
    pub turn: Arc<LaunchRequest>,
    pub event: EventRefPayload,
    pub commands: mpsc::Sender<DeliveryCommand>,
    pub engine: Option<DeliveryEngine>,
    pub tracker: Arc<TurnTracker>,
    pub base: String,
    pub key: String,
    server: JoinHandle<()>,
    pub routed: Arc<RoutedHarness>,
    pub routed_records: crate::fake_cma::FakeCma,
}
impl Drop for App {
    fn drop(&mut self) {
        self.server.abort();
    }
}
pub fn threaded_lark_envelope() -> Envelope {
    let mut envelope = Envelope::on("lark");
    envelope.group();
    envelope.lark_message()["root_id"] = "om_root".into();
    envelope
}

impl App {
    pub async fn new(
        replies: Vec<Reply>,
        ack_ms: u32,
        config: DeliveryConfig,
        provider_config: FakeProviderConfig,
    ) -> Self {
        Self::build(
            "telegram",
            (false, false),
            replies,
            ack_ms,
            config,
            provider_config,
            Arc::new(NoopObserver),
        )
        .await
    }
    /// [`App::standard`] whose delivery engine reports to `observer`.
    pub async fn observed(ack_ms: u32, observer: Arc<dyn ActivityObserver>) -> Self {
        Self::observed_with(
            ack_ms,
            DeliveryConfig::default(),
            FakeProviderConfig::default(),
            observer,
        )
        .await
    }
    pub async fn observed_with(
        ack_ms: u32,
        config: DeliveryConfig,
        provider_config: FakeProviderConfig,
        observer: Arc<dyn ActivityObserver>,
    ) -> Self {
        Self::build(
            "telegram",
            (false, false),
            vec![],
            ack_ms,
            config,
            provider_config,
            observer,
        )
        .await
    }
    /// A relay channel on `platform`. With `interactive`, the relay client holds an
    /// interaction store whose record service is unreachable, so any attempt to
    /// send native controls is visible as a rejection.
    pub async fn on(platform: &str, interactive: bool) -> Self {
        Self::build(
            platform,
            (interactive, false),
            vec![],
            0,
            DeliveryConfig::default(),
            FakeProviderConfig::default(),
            Arc::new(NoopObserver),
        )
        .await
    }
    pub async fn threaded_lark() -> Self {
        Self::build(
            "lark",
            (false, true),
            vec![],
            0,
            DeliveryConfig::default(),
            FakeProviderConfig::default(),
            Arc::new(NoopObserver),
        )
        .await
    }
    pub async fn observed_threaded_lark(
        provider_config: FakeProviderConfig,
        observer: Arc<dyn ActivityObserver>,
    ) -> Self {
        Self::build(
            "lark",
            (false, true),
            vec![],
            1,
            DeliveryConfig::default(),
            provider_config,
            observer,
        )
        .await
    }
    async fn build(
        platform: &str,
        mode: (bool, bool),
        replies: Vec<Reply>,
        ack_ms: u32,
        config: DeliveryConfig,
        provider_config: FakeProviderConfig,
        observer: Arc<dyn ActivityObserver>,
    ) -> Self {
        let (interactive, threaded) = mode;
        let fake = FakeReply::start(replies).await;
        let key = format!("nyx_{}", uuid::Uuid::new_v4().simple());
        let mut fixture = Fixture::on(
            platform,
            |value| {
                value["reply"]["ack_after_ms"] = ack_ms.into();
                if threaded {
                    value["sources"][0]["bot_id"] = "ou_bot".into();
                    value["reply"]["thread_contract"] =
                        json!({"version":1,"follow_chat_ids":["oc_chat"]});
                }
                value["secrets"]["agent_key_hash"] =
                    format!("sha256:{:x}", Sha256::digest(key.as_bytes())).into();
                value["secrets"]["provider_credential"] = key.clone().into();
                value["secrets"]["channel_key"] = "test-route-credential".into();
            },
            Default::default(),
        )
        .await;
        let envelope = if threaded {
            threaded_lark_envelope()
        } else {
            Envelope::on(platform)
        };
        assert_eq!(fixture.send(&envelope).await.status(), 202);
        let turn = Arc::new(fixture.recorder.requests.lock().unwrap().pop().unwrap());
        let event = turn
            .event_ref
            .open(&fixture.state.master_keys, super::relay_support::now())
            .unwrap()
            .payload;
        let tracker = TurnTracker::new(http::readiness::Readiness::initialized());
        let (commands, receiver) = mpsc::channel(256);
        let request_timeout = provider_config.terminal_delay + Duration::from_secs(2);
        let provider = FakeProvider::start_routed(provider_config).await;
        let registry=ProviderRegistry::parse(&json!([{"slug":"cma_codex","base_url":provider.base_url(),"kind":"responses_http","paths":{"agent_card":"/.well-known/agent-card.json","binding":"/api/v1/cmaeg/bindings/{binding_id}","conversation":"/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}","responses":"/api/v2/responses","recovery":{"response":"/api/v2/responses/{response_id}","events":"/api/v2/responses/{response_id}/events"}},"max_inflight":8}]).to_string()).unwrap();
        let providers = Arc::new(
            ProviderClient::new(registry, Duration::from_secs(1), request_timeout, 8).unwrap(),
        );
        let mut relay = RelayClient::new(&fake.base, config.reply_timeout).unwrap();
        if interactive {
            let records = RecordClient::new("http://127.0.0.1:9", "unused-service-bearer").unwrap();
            relay = relay.with_interactions(Arc::new(InteractionStore::new(
                records,
                fixture.state.master_keys.clone(),
                providers.clone(),
            )));
        }
        let engine = DeliveryEngine::start_observed(
            receiver,
            fixture.state.master_keys.clone(),
            relay,
            config.clone(),
            tracker.clone(),
            cmaeg::delivery::custom::CustomDelivery::new(
                "https://gateway.example".into(),
                Arc::default(),
            ),
            observer.clone(),
        );
        let routed_records = crate::fake_cma::FakeCma::start(false).await;
        let routed = Arc::new(compose_test_routed(
            RoutedTestDeps {
                records: cmaeg::records::RecordClient::new(&routed_records.base_url, "cma-service")
                    .unwrap(),
                keys: fixture.state.master_keys.clone(),
                providers: providers.clone(),
                authority: Arc::new(fixture.state.resolver.clone()),
                delivery: Arc::new(ShardedScheduler::new(commands.clone())),
                tracker: tracker.clone(),
                custom: cmaeg::delivery::custom::CustomDelivery {
                    activity: observer,
                    ..cmaeg::delivery::custom::CustomDelivery::new(
                        "https://gateway.example".into(),
                        Arc::default(),
                    )
                },
            },
            crate::routed_harness::RoutedTestConfig {
                delivery: config,
                ..Default::default()
            },
        ));
        let ingress = IngressState::new(
            fixture.state.resolver.clone(),
            fixture.state.master_keys.clone(),
            Default::default(),
            routed.clone(),
        )
        .unwrap()
        .with_routed(Some(routed.ingress.clone()));
        let tools = ToolsState {
            discord_thread_history: None,
            telegram_topics: None,
            discord_threads: None,
            native_lark_conversation_history: None,
            discord_conversation_history: None,
            complete_replies_enabled: false,
            commonmark_relay: Default::default(),
            whatsapp_templates_enabled: false,
            discord_interactions_enabled: false,
            native_discord_media_controls_enabled: false,
            native_discord_media_card_edits_enabled: false,
            native_discord_media_card_replacements_enabled: false,
            native_discord_media_card_sets_enabled: false,
            whatsapp_interactions_enabled: false,
            native_whatsapp_interactions_enabled: false,
            consumer_interactions_enabled: false,
            telegram_effects_issuance_enabled: false,
            native_telegram_media_controls_enabled: false,
            native_telegram_media_control_edits_enabled: false,
            native_media_edits: None,
            native_whatsapp_forms: None,
            native_typing: None,
            native_lark_effects: None,
            lark_effects_issuance_enabled: false,
            lark_effects: None,
            telegram_effects: None,
            native_media_enabled: false,
            native_lark_sticker_replies_enabled: false,
            native_lark_media_controls_enabled: false,
            native_lark_multi_image_controls_enabled: false,
            native_lark_media_card_replacements_enabled: false,
            native_media_presentations_enabled: false,
            native_discord_voice_enabled: false,
            native_telegram_structured_replies_enabled: false,
            native_whatsapp_structured_replies_enabled: false,
            native_telegram_albums_enabled: false,
            native_lark_thread_start_ready: false,
            whatsapp_reactions: None,
            native_discord_edits_enabled: false,
            discord_effects_issuance_enabled: false,
            discord_effects: None,
            relay_text_edits_enabled: false,
            lark_cards_enabled: false,
            resolver: fixture.state.resolver.clone(),
            keys: fixture.state.master_keys.clone(),
            providers,
            delivery: Arc::new(ShardedScheduler::new(commands.clone())),
            routed_replies: Some(routed.tool_replies.clone()),
            tracker: tracker.clone(),
            public_origin: "https://gateway.example".into(),
            public_api_url: "https://gateway.example".into(),
            public_api_aliases: vec![],
            advertise_public_api_url: true,
            media: None,
            downloads: Default::default(),
        };
        let router = http::callbacks::router(ingress).merge(http::tools::router(tools));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        fixture.url = format!("{base}/v1/callbacks/{}", fixture.id);
        let server = tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        });
        Self {
            fake,
            fixture,
            provider,
            turn,
            event,
            commands,
            engine: Some(engine),
            routed,
            routed_records,
            tracker,
            base,
            key,
            server,
        }
    }
    pub async fn standard(ack_ms: u32) -> Self {
        Self::new(
            vec![],
            ack_ms,
            DeliveryConfig::default(),
            FakeProviderConfig::default(),
        )
        .await
    }
    pub async fn outcome(&self, outcome: TurnOutcome) {
        self.commands
            .send(DeliveryCommand::StreamOutcome {
                turn: self.turn.clone(),
                outcome,
                answer_response_id: None,
                accepted_deadline: None,
            })
            .await
            .unwrap();
    }
    pub async fn reply(&self, value: Value) -> IntentReceipt {
        let message: OutboundMessage = serde_json::from_value(value).unwrap();
        let (receipt, received) = oneshot::channel();
        self.commands
            .send(DeliveryCommand::Reply {
                trace: tracing::Span::current(),
                channel: self.turn.channel.clone(),
                event: self.event.clone(),
                message,
                source: ReplySource::Tool,
                receipt,
            })
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(20), received)
            .await
            .unwrap()
            .unwrap()
    }
    pub async fn stop(&mut self) {
        self.routed.stop();
        self.routed.stopped().await;
        assert!(
            self.engine
                .take()
                .unwrap()
                .drain(Instant::now() + Duration::from_secs(5))
                .await
        );
    }
    pub async fn drain(&mut self) {
        self.routed_records
            .routed_settled(&self.fixture.state.master_keys)
            .await;
        assert!(
            self.engine
                .take()
                .unwrap()
                .drain(Instant::now() + Duration::from_secs(20))
                .await
        );
    }
}
