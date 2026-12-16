//! Compose CMAEG and drain turns, deliveries and connections on termination.
use crate::startup::{Refusal, StartupCheck};
use std::sync::Arc;
use tokio::sync::oneshot;
use tower_http::{catch_panic::CatchPanicLayer, limit::RequestBodyLimitLayer};

use crate::{
    connections, console, delivery,
    effective_config::{effect, registry},
    http, ingress, interactions, media, router_with_state, service_auth, telegram, telemetry,
    tools, turns, Config, REQUEST_BODY_LIMIT_BYTES,
};

pub(crate) struct ServeFeatureFlags {
    pub(crate) commonmark_relay: crate::config::CommonmarkRelay,
    pub(crate) complete_replies: bool,
    pub(crate) native_media: bool,
    pub(crate) relay_text_edits: bool,
    pub(crate) lark_cards: bool,
    pub(crate) consumer_interactions: bool,
    pub(crate) whatsapp_interactions: bool,
    pub(crate) whatsapp_templates: bool,
    pub(crate) telegram_effects: bool,
}

/// Compose CMAEG from `config` and run it until a process termination signal arrives.
pub(crate) async fn serve(mut config: Config, features: ServeFeatureFlags) -> Result<(), Refusal> {
    let ServeFeatureFlags {
        commonmark_relay,
        complete_replies,
        native_media,
        relay_text_edits,
        lark_cards,
        consumer_interactions,
        whatsapp_interactions,
        whatsapp_templates,
        telegram_effects,
    } = features;
    let replicas =
        crate::replicas::config::Config::from_env().check("parse CMAEG_REPLICAS_ENABLED")?;
    let kubernetes_service_host =
        crate::effective_config::native(&registry::KUBERNETES_SERVICE_HOST);
    crate::effective_config::masked(
        &registry::KUBERNETES_SERVICE_HOST,
        if kubernetes_service_host.is_some() {
            cma_effective_config::Origin::Env
        } else {
            cma_effective_config::Origin::Default
        },
    );
    listener::validate_replica_mode(
        replicas.enabled,
        config.listen,
        kubernetes_service_host.as_deref(),
    ).check("validate_replica_mode (CMAEG_REPLICAS_ENABLED=true is required for non-loopback Kubernetes listeners)")?;
    config
        .console
        .validate_replica_mode(replicas.enabled)
        .check("validate CMAEG_CONSOLE_SHARED_SESSIONS")?;
    let http_listener = listener::Http::prepare(&mut config)
        .await
        .check("prepare HTTP listener (CMAEG_LISTEN)")?;
    let service_auth =
        service_auth::ServiceAuth::from_config(&config).check("configure CMA service account")?;
    let request_audit = crate::request_audit::Writer::configured(&config, &service_auth)
        .check("configure CMAEG_REQUEST_AUDIT_ENABLED")?;
    // Prove the renewable credential before advertising gateway readiness.
    service_auth
        .bearer()
        .await
        .check("acquire CMA service-account bearer")?;
    let crate::serve_storage::Composition {
        records,
        creator_auth,
        browser,
        mongo_options,
    } = crate::serve_storage::compose(&config, service_auth.clone())
        .await
        .check("open Gateway record storage (CMAEG_MONGODB_URI, CMAEG_MONGODB_DATABASE)")?;
    let sender_stop = crate::serve_storage::sender_stop(&config, &records)
        .await
        .check("open sender-stop store (eg_sender_stop_records)")?;
    let console_sessions = console::prepare_sessions(&config.console, &records)
        .await
        .check("open Console session store")?;
    let metrics = telemetry::install().check("install Gateway metrics recorder")?;
    let (providers, runtime_switch_worker) =
        crate::runtime_policy::providers(&config, service_auth, records.worker_credentials())
            .check("configure provider runtime policy (CMAEG_RUNTIME_SWITCH_SOURCE)")?;
    let resource_connections = connections::relay_resources::ResourceConnections::new(
        creator_auth.clone(),
        &config.management.nyxid_base_url,
    )
    .check("configure relay resource connections (CMAEG_NYXID_BASE_URL)")?;
    let mut observers = console::observer::Observers::new(config.console.enabled);
    let mut state = http::ManagementState::observed(
        providers.clone(),
        records.clone(),
        creator_auth,
        config.management.clone(),
        config.channel_cache.clone(),
        observers.index.clone(),
    );
    crate::channels::profile_revision::configure(&config, &mut state)
        .check("configure channel profile revisions")?;
    state.sender_stop = sender_stop;
    state.channel_update_receipts_enabled = crate::config::channel_update_receipts_enabled()
        .check("configure CMAEG_CHANNEL_UPDATE_RECEIPTS_ENABLED")?;
    activity::configure(&config, &mut state, &mut observers)
        .await
        .check("open activity history store")?;
    let telegram = Arc::new(
        telegram::TelegramClient::production(config.delivery.reply_timeout)
            .check("configure Telegram HTTP client")?,
    );
    state.telegram = Some(telegram.clone());
    state.media_enabled = config.media.enabled;
    source_settings::configure(&config, &mut state)
        .await
        .check("configure channel source settings")?;
    state.outbound_messages_writes_enabled = config.outbound_messages_writes_enabled;
    state.outbound_relay = Some(
        delivery::relay_client::RelayClient::new(
            &config.management.nyxid_base_url,
            config.delivery.reply_timeout,
        )
        .check("configure relay delivery client")?
        .with_native_media(native_media)
        .with_whatsapp_templates(whatsapp_templates),
    );
    let whatsapp = crate::whatsapp::Client::production().check("configure WhatsApp HTTP client")?;
    state.whatsapp = Some(Arc::new(whatsapp.clone()));
    let whatsapp_receipts = Arc::new(crate::whatsapp::receipts::Store::new(
        (*state.records).clone(),
        state.master_keys.clone(),
    ));
    let _probes = state.readiness.start_probes(records);
    let tracker = turns::TurnTracker::new(state.readiness.clone());
    let drain_control = crate::replicas::drain::Control::new(
        state.master_keys.clone(),
        tracker.clone(),
        config.listen.port(),
        &config.management.public_url,
    );
    let replica_runtime = http_listener
        .start_replicas(replicas.enabled, &config, &state, &drain_control)
        .await
        .check("start replica membership")?;
    let (scheduler, outcomes) = delivery::router::ShardedScheduler::channel(256);
    let delivery: std::sync::Arc<dyn delivery::router::DeliverySink> = Arc::new(scheduler);
    let registry = delivery::sync::SyncRegistry::default();
    let registry = match &replica_runtime {
        Some(runtime) => registry.with_instance(runtime.partitions.membership().instance),
        None => registry,
    };
    let waiters = Arc::new(registry);
    let custom_delivery = delivery::custom::CustomDelivery::new(
        config.management.public_url.clone(),
        waiters.clone(),
    )
    .with_activity(observers.activity.clone());
    let interactions = Arc::new(interactions::InteractionStore::new(
        (*state.records).clone(),
        state.master_keys.clone(),
        providers.clone(),
    ));
    let whatsapp_forms = Arc::new(crate::whatsapp::forms::service::Forms::new(
        (*state.records).clone(),
        state.master_keys.clone(),
        state.resolver.clone(),
        interactions.as_ref().clone(),
        whatsapp.clone(),
        effect(&registry::WHATSAPP_FORMS, state.whatsapp_forms_available()),
        effect(
            &registry::WHATSAPP_FLOW_WRITES,
            state.whatsapp_flows_ready() && state.native_whatsapp_admission_enabled,
        ),
    ));
    let native_typing =
        source_settings::native_typing(&state).check("configure native typing clients")?;
    let (native_lark_controls, native_lark_thread_start) = source_settings::lark_issuance(&state);
    let tool_providers = Arc::new(config.media.tool_providers.clone());
    // The recorder is installed before the Console registers its gauge.
    let console = console::compose(&config, &state, observers.queue.take(), console_sessions)
        .await
        .check("compose Console")?;
    // Before the listener binds: a configured transformer must pass its
    // sandbox self-check, or the gateway does not start.
    let transformer = media::transform::setup::start_configured(&config)
        .await
        .check("check media transformer sandbox (CMAEG_MEDIA_FFMPEG_DIR)")?;
    // Inbound media and outbound voice share one transformer and its budgets.
    let media = media::service::compose(
        &config,
        media::service::ComposeDeps {
            resolver: state.resolver.clone(),
            keys: state.master_keys.clone(),
            tool_providers: tool_providers.clone(),
            telegram: telegram.clone(),
            transformer,
        },
    )
    .check("compose inbound media (CMAEG_MEDIA_ENABLED)")?;
    let delivery_engine = delivery::engine::DeliveryEngine::start_observed(
        outcomes,
        state.master_keys.clone(),
        delivery::relay_client::RelayClient::new(
            &config.management.nyxid_base_url,
            config.delivery.reply_timeout,
        )
        .check("configure relay delivery client")?
        .with_native_lark(
            crate::native_lark::Client::production().check("configure native Lark client")?,
            Arc::new(crate::native_lark::receipts::Store::new(
                (*state.records).clone(),
                state.master_keys.clone(),
            )),
        )
        .with_whatsapp(whatsapp, whatsapp_receipts.clone())
        .with_native_media_edits(
            true,
            Arc::new(crate::native_media::store::Store::new(
                (*state.records).clone(),
                state.master_keys.clone(),
            )),
        )
        .with_native_lark_config(native_lark_controls, native_lark_thread_start)
        .with_native_presentation_config(&config)
        .with_discord_voice_decoder(media.as_ref().and_then(|service| service.voice_decoder()))
        .with_native_whatsapp_config(&config)
        .with_complete_replies(complete_replies)
        .with_commonmark_platforms(commonmark_relay)
        .with_native_media(native_media)
        .with_text_edits(relay_text_edits)
        .with_discord_reactions(true)
        .with_native_discord_edits(true)
        .with_native_discord_effects(true)
        .with_native_discord_media_effects(true)
        .with_lark_cards(lark_cards)
        .with_lark_forms(true)
        .with_whatsapp_templates(whatsapp_templates)
        .with_whatsapp_interactions(whatsapp_interactions)
        .with_discord_interactions(true)
        .with_discord_forms(true)
        .with_discord_multiselect(true)
        .with_discord_media_controls(true)
        .with_discord_media_card_edits(true)
        .with_discord_media_card_replacements(true)
        .with_discord_media_card_sets(true)
        .with_discord_card_edits(true)
        .with_consumer_interactions(consumer_interactions)
        .with_telegram_effects(telegram_effects)
        .with_interactions(interactions.clone()),
        config.delivery.clone(),
        tracker.clone(),
        custom_delivery.clone(),
        observers.activity.clone(),
    );
    let routed = crate::serve_routed::compose(
        &config,
        &mut state,
        crate::serve_routed::Deps {
            media: media.clone(),
            tool_providers: tool_providers.clone(),
            delivery: delivery.clone(),
            tracker: tracker.clone(),
            custom: custom_delivery,
            partitions: replica_runtime
                .as_ref()
                .map(|runtime| runtime.partitions.clone()),
            whatsapp_forms: Some(whatsapp_forms.clone()),
        },
    )
    .await
    .check("compose routed delivery")?;
    let lark_effects =
        source_settings::lark_effects(native_lark_controls).check("configure Lark effects")?;
    let ingress = ingress::IngressState::new(
        state.resolver.clone(),
        state.master_keys.clone(),
        config.ingress.clone(),
        routed
            .ingress
            .completion_launcher(observers.activity.clone()),
    )
    .check("configure gateway ingress")?
    .with_profile_revisions(config.profile_revisions_enabled)
    .with_whatsapp_receipts(whatsapp_receipts)
    .with_telegram(telegram.clone())
    .with_routing_notice_relay(state.outbound_relay.clone())
    .with_telegram_effects(effect(&registry::TELEGRAM_INGRESS_EFFECTS, true))
    .with_interactions(interactions)
    .with_native_intake_config(&config)
    .with_routed(Some(routed.ingress.clone()))
    .with_activity_observer(observers.activity.clone());
    let tools_state = tools::ToolsState {
        native_typing: Some(native_typing),
        native_lark_conversation_history: source_settings::lark_history()
            .check("configure Lark history")?,
        discord_conversation_history: Some(
            source_settings::discord_history().check("configure Discord history")?,
        ),
        telegram_topics: source_settings::telegram_topics(&state, telegram.clone()),
        discord_threads: state
            .native_discord_thread_lifecycle_enabled
            .then(|| crate::discord::DiscordRest::new().map(tools::DiscordThreads::new))
            .transpose()
            .check("configure Discord HTTP client")?
            .map(Arc::new),
        discord_thread_history: Some(Arc::new(tools::DiscordThreadHistory::new(
            crate::discord::DiscordRest::new().check("configure Discord HTTP client")?,
        ))),
        complete_replies_enabled: complete_replies,
        commonmark_relay,
        routed_replies: Some(routed.tool_replies.clone()),
        telegram_effects_issuance_enabled: telegram_effects,
        native_media_edits: Some(Arc::new(crate::native_media::Client::new(
            telegram.clone(),
            crate::discord::DiscordRest::new().check("configure Discord HTTP client")?,
            true,
        ))),
        native_whatsapp_forms: Some(whatsapp_forms.clone()),
        native_lark_effects: Some(lark_effects),
        lark_effects_issuance_enabled: true,
        lark_effects: Some(Arc::new(
            tools::message_effects::lark_transport::LarkEffectsClient::new(
                &config.management.nyxid_base_url,
            )
            .check("configure Lark effects transport")?,
        )),
        telegram_effects: Some(Arc::new(tools::MessageEffectsClient::new(telegram))),
        whatsapp_templates_enabled: whatsapp_templates,
        discord_interactions_enabled: true,
        native_discord_media_controls_enabled: true,
        native_discord_media_card_edits_enabled: true,
        native_discord_media_card_replacements_enabled: true,
        native_discord_media_card_sets_enabled: true,
        whatsapp_interactions_enabled: whatsapp_interactions,
        native_whatsapp_interactions_enabled: config.native_whatsapp_interactions_enabled,
        consumer_interactions_enabled: consumer_interactions,
        native_media_enabled: native_media,
        native_lark_sticker_replies_enabled: true,
        native_lark_thread_start_ready: native_lark_thread_start,
        native_lark_media_controls_enabled: effect(
            &registry::LARK_MEDIA_CONTROLS,
            native_lark_controls,
        ),
        native_lark_multi_image_controls_enabled: true,
        native_lark_media_card_replacements_enabled: true,
        native_discord_voice_enabled: config.native_discord_voice_enabled,
        native_whatsapp_structured_replies_enabled: effect(
            &registry::WHATSAPP_STRUCTURED_REPLIES,
            config.native_whatsapp_structured_replies_enabled,
        ),
        whatsapp_reactions: Some(Arc::new(tools::WhatsappReactionsClient::new(
            crate::whatsapp::Client::production().check("configure WhatsApp HTTP client")?,
            config.native_whatsapp_reactions_enabled,
        ))),
        relay_text_edits_enabled: relay_text_edits,
        native_discord_edits_enabled: true,
        discord_effects_issuance_enabled: effect(&registry::DISCORD_EFFECTS_ISSUANCE, true),
        discord_effects: Some(Arc::new(
            tools::DiscordEffectsClient::new(
                crate::discord::DiscordRest::new().check("configure Discord HTTP client")?,
            )
            .with_card_effects(true)
            .with_received_reactions(true),
        )),
        lark_cards_enabled: lark_cards,
        resolver: state.resolver.clone(),
        keys: state.master_keys.clone(),
        providers,
        delivery,
        tracker: tracker.clone(),
        public_origin: config.management.public_url.clone(),
        public_api_url: config.management.public_api_url.clone(),
        public_api_aliases: config.management.public_api_aliases.clone(),
        advertise_public_api_url: config.management.advertise_public_api_url,
        media,
        downloads: Arc::new(
            tools::MediaDownloads::default().with_link_ttl(config.media.link_ttl_seconds),
        ),
    };
    let connections = connections::ConnectionService::new(state.clone(), tools_state.clone());
    let completion_launcher = routed
        .ingress
        .completion_launcher(observers.activity.clone());
    let _connection_worker = connections.start_completion_worker(completion_launcher);
    let (listener, ephemeral) = http_listener
        .bind(config.listen)
        .await
        .check("bind HTTP listener (CMAEG_LISTEN)")?;
    let github_initialization =
        crate::github::Initialization::start(state.clone(), ingress.clone(), mongo_options);
    let ingress = ingress.with_receipt_observer(Arc::new(connections.clone()));
    let metrics = crate::serve_routed::start_metrics(config.metrics_listen, metrics, &routed)
        .await
        .check("bind metrics listener (CMAEG_METRICS_LISTEN)")?;
    let replica_routes = routed.replica_routes.clone();
    let routed_tool_replies = routed.tool_replies.clone();
    let routed_workers = crate::serve_routed::start_workers(routed, state.readiness.clone());
    // Readers and recovery remain active when controls/forms issuance is disabled.
    let native_lark_controls = crate::native_lark::control_recovery::Worker::start(
        ingress.clone(),
        state.readiness.clone(),
    );
    let whatsapp_form_worker = state.whatsapp_flows_ready().then(|| {
        crate::whatsapp::forms::worker::Worker::start(
            ingress.clone(),
            whatsapp_forms.provisioner.clone(),
            Some(routed_tool_replies),
            state.readiness.clone(),
        )
    });
    let native_discord = crate::discord::lifecycle::Worker::start(
        &config.native_discord,
        state.native_discord.clone(),
        (*state.records).clone(),
        state.master_keys.clone(),
        ingress.clone(),
        state.readiness.clone(),
        replica_runtime
            .as_ref()
            .map(|runtime| runtime.partitions.membership()),
    )
    .map_err(|_| Refusal::reason("configure native Discord runtime"))?;
    listener::announce(&listener, metrics.address(), ephemeral)
        .check("announce gateway listeners")?;
    tracing::info!(bind = %config.listen, "CMAEG listening");
    let (shutdown_started, shutdown_signal) = oneshot::channel();
    let snapshot_log =
        listener::publish_effective_config(&state, &listener, metrics.address(), true, true);
    let side_messages = delivery_engine.side_messages_if(config.event_side_messages_enabled);
    let tools_router_state =
        tools::ToolsRouterState::with_sender_stop(tools_state, state.sender_stop.clone());
    let router = router_with_state(state)
        .merge(drain_control.router(replicas.enabled))
        .merge(replica_routes)
        .merge(public_routes::ingress_callbacks(ingress, waiters))
        .merge(http::connections::router(connections.clone()))
        .merge(http::relay_resource_connections::router(
            resource_connections,
        ))
        .merge(http::connection_browser::router(connections))
        .merge(http::tools::gateway_router(
            tools_router_state,
            side_messages,
        ))
        .layer(RequestBodyLimitLayer::new(REQUEST_BODY_LIMIT_BYTES))
        .layer(CatchPanicLayer::custom(http::problems::panic_response));
    let router = public_routes::mount(router, browser, console, request_audit);
    listener::drive_http(
        listener,
        router,
        shutdown_signal,
        snapshot_log,
        async move {
            tokio::select! {
                _ = shutdown::wait_for_shutdown_signal() => drain_control.start(),
                _ = drain_control.requested() => {}
            }
            if let Some(worker) = runtime_switch_worker {
                worker.stop().await;
            }
            let deadline = shutdown::Drain {
                tracker,
                drain_timeout: config.turns.drain,
                native_lark_controls,
                whatsapp_form_worker,
                native_discord,
                routed_workers,
                github_initialization: Some(github_initialization),
                delivery_engine,
            }
            .run()
            .await;
            let _ = shutdown_started.send(deadline);
        },
    )
    .await
    .check("serve HTTP listener (CMAEG_LISTEN)")
}

#[path = "serve_listener.rs"]
mod listener;
#[path = "serve_shutdown.rs"]
mod shutdown;

#[path = "serve_activity.rs"]
mod activity;

#[path = "serve_record_client.rs"]
mod record_client_impl;
pub(crate) use record_client_impl::record_client;

#[path = "serve_source_settings.rs"]
mod source_settings;

#[path = "serve_public_routes.rs"]
mod public_routes;
