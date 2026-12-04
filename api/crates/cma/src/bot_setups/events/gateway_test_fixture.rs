use super::*;

#[derive(Clone)]
pub(super) struct Backend {
    pub(super) blob: Arc<Mutex<Vec<u8>>>,
    pub(super) contexts: Arc<Mutex<Arc<MongoBotSetupContextStore>>>,
    pub(super) model_calls: Arc<AtomicUsize>,
}
pub(super) async fn record(State(state): State<Backend>) -> Json<Value> {
    Json(json!({"blob":STANDARD.encode(state.blob.lock().unwrap().as_slice()),"version":1}))
}
pub(super) async fn retained(
    State(state): State<Backend>,
    Path((binding, conversation, event)): Path<(String, String, String)>,
    headers: HeaderMap,
) -> Response {
    if binding != BINDING
        || headers.get("authorization").and_then(|v| v.to_str().ok())
            != Some(&format!("Bearer {KEY}"))
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let store = state.contexts.lock().unwrap().clone();
    match store.get(&binding, &conversation, &event).await.unwrap() {
        Some(snapshot) => Json(snapshot).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
pub(super) async fn model(State(state): State<Backend>) -> StatusCode {
    state.model_calls.fetch_add(1, Ordering::SeqCst);
    StatusCode::INTERNAL_SERVER_ERROR
}
pub(super) async fn serve(router: Router) -> (String, JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    (
        base,
        tokio::spawn(async move {
            axum::serve(listener, router).await.unwrap();
        }),
    )
}
pub(super) fn gateway(backend: &str, keys: Arc<MasterKeyRing>) -> ToolsState {
    let records = Arc::new(RecordClient::new(backend, "service-fixture").unwrap());
    let registry = ProviderRegistry::parse(&json!([{"slug":"cma_codex","base_url":backend,"kind":"responses_http","paths":{"agent_card":"/.well-known/agent-card.json","binding":"/api/v1/cmaeg/bindings/{binding_id}","conversation":"/api/v1/cmaeg/bindings/{binding_id}/conversations/{conversation_id}","responses":"/api/v2/responses"},"max_inflight":1}]).to_string()).unwrap();
    ToolsState {
        commonmark_relay: Default::default(),
        native_media_presentations_enabled: false,
        native_discord_voice_enabled: false,
        native_whatsapp_forms: None,
        native_typing: None,
        discord_thread_history: None,
        telegram_topics: None,
        discord_threads: None,
        native_lark_conversation_history: None,
        discord_conversation_history: None,
        complete_replies_enabled: false,
        routed_replies: None,
        telegram_effects_issuance_enabled: false,
        native_telegram_media_controls_enabled: false,
        native_discord_media_controls_enabled: false,
        native_discord_media_card_edits_enabled: false,
        native_discord_media_card_replacements_enabled: false,
        native_discord_media_card_sets_enabled: false,
        native_telegram_media_control_edits_enabled: false,
        native_media_edits: None,
        native_lark_effects: None,
        lark_effects_issuance_enabled: false,
        lark_effects: None,
        telegram_effects: None,
        native_discord_edits_enabled: false,
        discord_effects_issuance_enabled: false,
        discord_effects: None,
        lark_cards_enabled: false,
        resolver: ChannelResolver::new(records, keys.clone(), ChannelCacheConfig::default()),
        keys,
        providers: Arc::new(
            ProviderClient::new(registry, Duration::from_secs(1), Duration::from_secs(1), 1)
                .unwrap(),
        ),
        delivery: Arc::new(cmaeg::delivery::router::ShardedScheduler::new(
            tokio::sync::mpsc::channel(1).0,
        )),
        tracker: TurnTracker::new(Readiness::initialized()),
        public_origin: "https://gateway.example".into(),
        public_api_url: "https://gateway.example".into(),
        public_api_aliases: vec![],
        advertise_public_api_url: true,
        whatsapp_templates_enabled: false,
        whatsapp_interactions_enabled: false,
        native_whatsapp_interactions_enabled: false,
        native_whatsapp_media_controls_enabled: false,
        discord_interactions_enabled: false,
        consumer_interactions_enabled: false,
        native_media_enabled: false,
        native_lark_sticker_replies_enabled: false,
        native_lark_media_controls_enabled: false,
        native_lark_multi_image_controls_enabled: false,
        native_lark_media_card_replacements_enabled: false,
        native_telegram_structured_replies_enabled: false,
        native_whatsapp_structured_replies_enabled: false,
        native_telegram_albums_enabled: false,
        native_lark_thread_start_ready: false,
        native_whatsapp_outbound_media_enabled: false,
        whatsapp_reactions: None,
        native_whatsapp_templates_enabled: false,
        native_whatsapp_groups_enabled: false,
        relay_text_edits_enabled: false,
        media: None,
        downloads: Default::default(),
    }
}
