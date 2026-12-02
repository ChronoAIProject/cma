//! Common gateway state for delayed native reply transport tests.
use crate::{
    channels::resolver::ChannelResolver,
    http,
    records::RecordClient,
    tools::{ToolsRouterState, ToolsState},
    turns::{routed::adapter_test_server::HttpServer, TurnTracker},
};
use cmaeg_core::seal::MasterKeyRing;
use std::{sync::Arc, time::Duration};

pub(crate) fn state(
    records: RecordClient,
    keys: Arc<MasterKeyRing>,
    provider: &HttpServer,
) -> ToolsState {
    let (delivery, _) = tokio::sync::mpsc::channel(16);
    let tools = ToolsState {
        commonmark_relay: Default::default(),
        discord_thread_history: None,
        telegram_topics: None,
        discord_threads: None,
        native_lark_conversation_history: None,
        discord_conversation_history: None,
        complete_replies_enabled: false,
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
        resolver: ChannelResolver::new(Arc::new(records.clone()), keys.clone(), Default::default()),
        keys: keys.clone(),
        providers: provider.client(true, Duration::from_secs(2)),
        delivery: Arc::new(crate::delivery::router::ShardedScheduler::new(delivery)),
        routed_replies: None,
        tracker: TurnTracker::new(http::readiness::Readiness::initialized()),
        public_origin: "https://gateway.example".into(),
        public_api_url: "https://gateway.example".into(),
        public_api_aliases: vec![],
        advertise_public_api_url: true,
        media: None,
        downloads: Default::default(),
    };
    ToolsRouterState {
        tools,
        sender_stop: Arc::new(crate::tools::SenderStopCoordinator::new(
            records.clone(),
            keys.clone(),
            "https://issuer.example",
        )),
    }
    .into_tools()
}
