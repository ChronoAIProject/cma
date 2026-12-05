use super::*;
use crate::{
    auth::CreatorAuthenticator,
    providers::{ProviderClient, ProviderRegistry},
};
use std::time::Duration;

fn config() -> Config {
    Config {
        listen: "127.0.0.1:0".parse().unwrap(),
        metrics_listen: "127.0.0.1:0".parse().unwrap(),
        providers: ProviderRegistry::parse("[]").unwrap(),
        provider_connect_timeout: Duration::from_secs(1),
        provider_request_timeout: Duration::from_secs(1),
        provider_max_inflight: 2,
        management: crate::ManagementConfig {
            console_public_url: None,
            public_url: "https://gateway.example".into(),
            public_api_url: "https://gateway.example".into(),
            public_api_aliases: vec![],
            advertise_public_api_url: true,
            master_keys: Arc::new(crate::ingress::routing_plan::fixture::keys()),
            cma_base_url: "https://manager.example".into(),
            cma_service_token: cmaeg_core::channel::Secret::new("composition-fixture"),
            nyxid_base_url: "https://identity.example".into(),
            tools_nyxid_slug: "cmaeg".into(),
        },
        cma_service_account: None,
        channel_cache: Default::default(),
        managed_telegram_setup_enabled: false,
        profile_revisions_enabled: false,
        native_split_text_refs_enabled: false,
        native_telegram_media_edits_enabled: false,
        native_telegram_media_controls_enabled: false,
        native_telegram_media_control_edits_enabled: false,
        native_whatsapp_forms_enabled: false,
        native_typing_enabled: false,
        native_whatsapp_media_enabled: false,
        native_media_presentations_enabled: false,
        native_discord_voice_enabled: false,
        native_telegram_structured_replies_enabled: false,
        native_whatsapp_structured_replies_enabled: false,
        native_telegram_albums_enabled: false,
        native_whatsapp_interactions_enabled: false,
        native_whatsapp_reactions_enabled: false,
        native_telegram_received_reactions_enabled: false,
        native_telegram_message_events_writes_enabled: false,
        native_telegram_member_joins_enabled: false,
        relay_telegram_member_joins_enabled: false,
        native_telegram_topic_lifecycle_enabled: false,
        native_telegram_topic_creation_enabled: false,
        native_telegram_general_topic_lifecycle_enabled: false,
        native_discord: Default::default(),
        outbound_messages_writes_enabled: false,
        event_side_messages_enabled: false,
        ingress: Default::default(),
        turns: Default::default(),
        delivery: Default::default(),
        media: Default::default(),
        routing: Default::default(),
        stt: Default::default(),
        transformer: Default::default(),
        console: Default::default(),
    }
}

#[tokio::test]
#[ignore = "requires authenticated disposable Mongo replica set"]
async fn compose_and_workers_use_durable_partitions() {
    let database = crate::replicas::mongo_fixture::Fixture::new().await;
    let node = database.node(1).await;
    let mut config = config();
    config.management.master_keys = database.keys();
    assert!(config.routing.execution_records.is_empty());
    let providers = Arc::new(
        ProviderClient::new(
            config.providers.clone(),
            config.provider_connect_timeout,
            config.provider_request_timeout,
            config.provider_max_inflight,
        )
        .unwrap(),
    );
    let mut state = ManagementState::new(
        providers,
        Arc::new(database.records("https://manager.example").await),
        Arc::new(CreatorAuthenticator::new("https://identity.example").unwrap()),
        config.management.clone(),
        config.channel_cache.clone(),
    );
    let (delivery, _outcomes) = crate::delivery::router::ShardedScheduler::channel(1);
    let tracker = TurnTracker::new(state.readiness.clone());
    let composition: Composition = compose(
        &config,
        &mut state,
        Deps {
            media: None,
            tool_providers: Arc::new(Default::default()),
            delivery: Arc::new(delivery),
            tracker,
            custom: CustomDelivery::new(
                config.management.public_url.clone(),
                Arc::new(Default::default()),
            ),
            partitions: Some(node.partitions.clone()),
        },
    )
    .await
    .unwrap();
    assert!(composition.media_scheduler.is_none());
    assert!(state.routed_custom_sync_enabled);
    let mut workers = start_workers(composition, state.readiness.clone());
    assert_eq!(workers.len(), 1);
    for worker in &mut workers {
        assert!(
            worker
                .drain(std::time::Instant::now() + Duration::from_secs(5))
                .await
        );
    }
    drop(workers);
    drop(state);
    drop(node);
    database.cleanup().await;
}

#[tokio::test]
async fn compose_without_partitions_starts_the_durable_recovery_worker() {
    let server = crate::ingress::routing_store::test_server::Server::start_realtime().await;
    let mut config = config();
    config.routing.legacy_recovery_pacing_enabled = true;
    let providers = Arc::new(
        ProviderClient::new(
            config.providers.clone(),
            config.provider_connect_timeout,
            config.provider_request_timeout,
            config.provider_max_inflight,
        )
        .unwrap(),
    );
    let mut state = ManagementState::new(
        providers,
        Arc::new(server.records.clone()),
        Arc::new(CreatorAuthenticator::new("https://identity.example").unwrap()),
        config.management.clone(),
        config.channel_cache.clone(),
    );
    let (delivery, _outcomes) = crate::delivery::router::ShardedScheduler::channel(1);
    let tracker = TurnTracker::new(state.readiness.clone());
    let composition = compose(
        &config,
        &mut state,
        Deps {
            media: None,
            tool_providers: Arc::new(Default::default()),
            delivery: Arc::new(delivery),
            tracker,
            custom: CustomDelivery::new(
                config.management.public_url.clone(),
                Arc::new(Default::default()),
            ),
            partitions: None,
        },
    )
    .await
    .unwrap();
    assert!(composition.media_scheduler.is_none());
    assert!(!state.routed_custom_sync_enabled);
    let mut workers = start_workers(composition, state.readiness.clone());
    assert_eq!(workers.len(), 1);
    assert!(
        workers[0]
            .drain(std::time::Instant::now() + Duration::from_secs(5))
            .await
    );
}
