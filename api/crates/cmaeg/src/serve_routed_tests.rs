use super::*;
use crate::{
    auth::CreatorAuthenticator,
    providers::{ProviderClient, ProviderRegistry},
};
use std::time::Duration;

pub(crate) fn config() -> Config {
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
        native_telegram_member_joins_enabled: false,
        relay_telegram_member_joins_enabled: false,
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
            whatsapp_forms: None,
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
            whatsapp_forms: None,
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

#[tokio::test]
async fn compose_preserves_retained_form_suppression_on_unavailable_probe_and_issuance_off() {
    use crate::{
        interactions::InteractionStore,
        records::WhatsappFlowsReadiness,
        turns::routed::ToolReplyStatus,
        whatsapp::forms::{
            service::Forms,
            suppression_fixture::{auto_final_effect, SuppressionHarness},
            test_fixture::message,
        },
    };
    use serde_json::json;
    use std::sync::atomic::Ordering;

    for (readiness, expect_reader) in [
        (WhatsappFlowsReadiness::Unavailable, true),
        (WhatsappFlowsReadiness::Ready, true),
        (WhatsappFlowsReadiness::Unprovisioned, false),
    ] {
        let h = SuppressionHarness::new(false).await;
        h.accept_turn().await;
        let (_card, selector) = h.prepare_ready().await;
        let channel = h
            .resolver
            .resolve_current(h.plan.identity.channel_id.as_str())
            .await
            .unwrap();
        let event = h
            .event_ref
            .open(
                &crate::ingress::routing_plan::fixture::keys(),
                h.server.memory.clock.load(Ordering::SeqCst),
            )
            .unwrap()
            .payload;
        // Seed pre-existing retained Bound form card (legacy writer, no ReplyStore guard).
        h.forms
            .commit(
                &channel,
                &event,
                &message(),
                &selector,
                "retained-before-restart",
                tokio::time::Instant::now() + Duration::from_secs(8),
            )
            .await
            .unwrap();
        assert_eq!(h.graph.calls.load(Ordering::SeqCst), 1);

        let mut cfg = config();
        cfg.native_whatsapp_forms_enabled = false;
        let providers = Arc::new(
            ProviderClient::new(
                cfg.providers.clone(),
                cfg.provider_connect_timeout,
                cfg.provider_request_timeout,
                cfg.provider_max_inflight,
            )
            .unwrap(),
        );
        let mut state = ManagementState::new(
            providers.clone(),
            Arc::new(h.server.records.clone()),
            Arc::new(CreatorAuthenticator::new("https://identity.example").unwrap()),
            cfg.management.clone(),
            cfg.channel_cache.clone(),
        );
        state.whatsapp_flows_readiness = readiness;
        state.native_whatsapp_forms_enabled = false;
        let interactions = Arc::new(InteractionStore::new(
            h.server.records.clone(),
            cfg.management.master_keys.clone(),
            providers,
        ));
        let composed_forms = Arc::new(Forms::new(
            h.server.records.clone(),
            cfg.management.master_keys.clone(),
            state.resolver.clone(),
            interactions.as_ref().clone(),
            crate::whatsapp::Client::production().unwrap(),
            false,
            false,
        ));
        let (delivery_sink, _outcomes) = crate::delivery::router::ShardedScheduler::channel(4);
        let tracker = TurnTracker::new(state.readiness.clone());
        let composition = compose(
            &cfg,
            &mut state,
            Deps {
                media: None,
                tool_providers: Arc::new(Default::default()),
                delivery: Arc::new(delivery_sink),
                tracker,
                custom: CustomDelivery::new(
                    cfg.management.public_url.clone(),
                    Arc::new(Default::default()),
                ),
                partitions: None,
                whatsapp_forms: Some(composed_forms),
            },
        )
        .await
        .unwrap();

        let mut composed_journal = composition.tool_replies.journal.clone();
        assert_eq!(
            composed_journal.whatsapp_flow_cards.is_some(),
            expect_reader
        );
        let clock = h.server.memory.clock.clone();
        composed_journal.clock = Arc::new(move || clock.load(Ordering::SeqCst));
        let (mut lease, body) = h.claim_accepted().await;
        let (tx_d, mut rx_d) = tokio::sync::mpsc::channel(4);
        let composed_delivery = crate::turns::routed::RoutedDelivery::new(
            h.server.store(),
            composed_journal.clone(),
            Arc::new(h.resolver.clone()),
            DeliveryCoordinator::new(Arc::new(crate::delivery::router::ShardedScheduler::new(
                tx_d,
            ))),
        );
        h.server.memory.flow_reads.lock().unwrap().clear();
        let status = composed_delivery
            .tool_reply_status(&h.plan.identity, &h.target().id, &lease, &body)
            .await
            .unwrap();
        if expect_reader {
            assert_eq!(
                status,
                ToolReplyStatus::Confirmed,
                "readiness={readiness:?}"
            );
            // Marked primary_v1 is also suppressed by the composed journal with a durable refusal receipt.
            let mut primary_journal = composed_journal;
            primary_journal.accepted_answer_receipts = true;
            let (tx_p, mut rx_p) = tokio::sync::mpsc::channel(4);
            let primary_delivery = crate::turns::routed::RoutedDelivery::new(
                h.server.store(),
                primary_journal,
                Arc::new(h.resolver.clone()),
                DeliveryCoordinator::new(Arc::new(crate::delivery::router::ShardedScheduler::new(
                    tx_p,
                ))),
            );
            let raw = json!({
                "type": "response.output_item.done",
                "sequence_number": 1,
                "output_index": 0,
                "item": {
                    "id": "composed_primary",
                    "type": "message",
                    "role": "assistant",
                    "cmaeg_delivery": "primary_v1",
                    "content": [{"type": "output_text", "text": "primary"}]
                }
            });
            let frame = crate::providers::RecoveryEvent {
                trace_contract: false,
                trace: None,
                response_id: "resp_accepted".into(),
                sequence_number: 1,
                event: crate::providers::ResponsesEvent::OutputItemDone {
                    index: 0,
                    item: crate::providers::OutputItem::Message {
                        id: "composed_primary".into(),
                        text_so_far: "primary".into(),
                    },
                },
                raw,
            };
            assert!(matches!(
                primary_delivery
                    .deliver_frame(
                        &h.plan.identity,
                        &h.target().id,
                        &mut lease,
                        &frame,
                        auto_final_effect(),
                    )
                    .await
                    .unwrap(),
                crate::turns::routed::FrameDelivery::Settled { .. }
            ));
            assert!(rx_p.try_recv().is_err());
            assert!(rx_d.try_recv().is_err());
            let ans = primary_delivery
                .tool_replies()
                .accepted_answer_receipt(
                    h.caller,
                    &channel,
                    crate::turns::routed::AnswerReceiptLookup {
                        channel_id: channel.id.clone(),
                        binding_id: h.target().launch.provider.binding_id.clone(),
                        event_id: h.plan.identity.event_id.clone(),
                        response_id: "resp_accepted".into(),
                        item_id: "composed_primary".into(),
                    },
                )
                .await
                .unwrap()
                .unwrap();
            let v = serde_json::to_value(&ans.result).unwrap();
            assert_eq!(v["dispatch"], "not_dispatched");
            assert_eq!(v["outcome"], "rejected");
            assert_eq!(v["reason"], "refused_before_dispatch");
        } else {
            assert_eq!(status, ToolReplyStatus::None);
            assert!(h.server.memory.flow_reads.lock().unwrap().is_empty());
        }
        let mut workers = start_workers(composition, state.readiness.clone());
        for worker in &mut workers {
            assert!(
                worker
                    .drain(std::time::Instant::now() + Duration::from_secs(5))
                    .await
            );
        }
    }
    // A slow/timed-out probe classifies as Unavailable (never Unprovisioned).
    let timed_out =
        crate::records::probe_whatsapp_flows_with_timeout(Duration::from_millis(10), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            WhatsappFlowsReadiness::Ready
        })
        .await;
    assert_eq!(timed_out, WhatsappFlowsReadiness::Unavailable);
}
