use super::*;
use crate::custom_execution::{body, post, replay_providers};
use std::sync::atomic::Ordering;

async fn custom_capability(base: &str) -> bool {
    let capabilities: serde_json::Value = Client::new()
        .get(format!("{base}/v1/channel-capabilities"))
        .bearer_auth("token-alice")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    capabilities["relay_authoring"]["custom_durable_execution_enabled"]
        .as_bool()
        .unwrap()
}

fn connections(state: &ManagementState) -> cmaeg::connections::ConnectionService {
    let (delivery, _receiver) = tokio::sync::mpsc::channel(1);
    let tools = cmaeg::tools::ToolsState {
        discord_thread_history: None,
        telegram_topics: None,
        discord_threads: None,
        native_lark_conversation_history: None,
        discord_conversation_history: None,
        complete_replies_enabled: false,
        commonmark_relay: Default::default(),
        resolver: state.resolver.clone(),
        keys: state.master_keys.clone(),
        providers: state.providers.clone(),
        delivery: Arc::new(cmaeg::delivery::router::ShardedScheduler::new(delivery)),
        routed_replies: None,
        tracker: cmaeg::turns::TurnTracker::new(cmaeg::http::readiness::Readiness::initialized()),
        public_origin: state.public_url.clone(),
        public_api_url: state.public_api_url.clone(),
        public_api_aliases: state.public_api_aliases.clone(),
        advertise_public_api_url: state.advertise_public_api_url,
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
        media: None,
        downloads: Default::default(),
    };
    cmaeg::connections::ConnectionService::new(state.clone(), tools)
}

#[tokio::test]
async fn http_store_supports_durable_custom_creation_and_surfaces_write_failure() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    for replay in [true, false] {
        let mut state = management_state(&provider, &cma, &nyxid, key_ring(1));
        if replay {
            let registry =
                ProviderRegistry::parse(&replay_providers(&provider).to_string()).unwrap();
            state.providers = Arc::new(
                ProviderClient::new(
                    registry,
                    std::time::Duration::from_secs(1),
                    std::time::Duration::from_secs(2),
                    8,
                )
                .unwrap(),
            );
        }
        state.custom_durable_execution_enabled = replay;
        let connections = connections(&state);
        let (base, stop, task) = serve_router(
            router_with_state(state).merge(cmaeg::http::connections::router(connections)),
        )
        .await;
        assert_eq!(custom_capability(&base).await, replay, "HTTP record store");

        let created = post(&base, &body(true)).await;
        let status = created.status();
        let result: serde_json::Value = created.json().await.unwrap();
        if replay {
            assert_eq!(status, 201, "{result}");
            assert_eq!(result["definition"]["durable_custom_execution"], true);

            let records_before = cma.records().len();
            let writes_before = cma.writes.load(Ordering::SeqCst);
            cma.fail_put.store(true, Ordering::SeqCst);
            let mut request = body(true);
            request["record_id"] = uuid::Uuid::new_v4().to_string().into();
            let response = post(&base, &request).await;
            assert_eq!(response.status(), 503, "{}", response.text().await.unwrap());
            assert!(cma.writes.load(Ordering::SeqCst) > writes_before);
            assert_eq!(cma.records().len(), records_before);
            cma.fail_put.store(false, Ordering::SeqCst);
        } else {
            assert_eq!(status, 400, "{result}");
        }
        stop.send(()).unwrap();
        task.await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo fixture"]
async fn mongo_store_supports_durable_custom_creation() {
    let provider = FakeProvider::start(FakeProviderConfig::default()).await;
    let cma = FakeCma::start(false).await;
    let nyxid = FakeNyxid::start().await;
    let files = MountedSecrets::new();
    let mut command = files.command("127.0.0.1:0", &cma, &nyxid, &provider);
    let binary = std::path::Path::new(command.as_std().get_program());
    let database = database::DatabaseFixture::replicas(binary).await;
    database.configure_gateway(&mut command);
    command.env("CMAEG_PROVIDERS", replay_providers(&provider).to_string());
    let gateway = EphemeralGateway::start(command, &files.dir.join("mongo.log")).await;
    assert!(custom_capability(&gateway.base).await);

    let response = post(&gateway.base, &body(true)).await;
    let status = response.status();
    let result: serde_json::Value = response.json().await.unwrap();
    assert_eq!(status, 201, "{result}");
    assert_eq!(result["definition"]["durable_custom_execution"], true);
    assert_eq!(cma.writes.load(Ordering::SeqCst), 0);

    gateway.shutdown().await;
    database
        .admin
        .database(&database.name)
        .drop()
        .await
        .unwrap();
}
