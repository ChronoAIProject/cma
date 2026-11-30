use super::*;
use crate::effective_config::{self as capture, registry};
use cma_effective_config::Origin;

impl Config {
    /// Read configuration from the process environment.
    pub fn from_env() -> Result<Self, ConfigError> {
        crate::telemetry::turn_trace::config::enabled()?;
        let input = capture::unicode(&registry::CMAEG_LISTEN);
        let source = capture::origin(&input);
        let value = input.unwrap_or_else(|_| "0.0.0.0:8090".to_owned());
        let listen = value.parse().map_err(|source| ConfigError::InvalidListen {
            name: CMAEG_LISTEN,
            value,
            source,
        })?;
        capture::masked(&registry::CMAEG_LISTEN, source);
        let input = capture::unicode(&registry::CMAEG_METRICS_LISTEN);
        let source = capture::origin(&input);
        let value = input.unwrap_or_else(|_| "0.0.0.0:9091".to_owned());
        let metrics_listen = value.parse().map_err(|source| ConfigError::InvalidListen {
            name: CMAEG_METRICS_LISTEN,
            value,
            source,
        })?;
        capture::masked(&registry::CMAEG_METRICS_LISTEN, source);
        let input = capture::unicode(&registry::CMAEG_PROVIDERS);
        let source = capture::origin(&input);
        let providers_json = input.unwrap_or_else(|_| "[]".to_owned());
        let providers = ProviderRegistry::parse(&providers_json)?;
        capture::masked(&registry::CMAEG_PROVIDERS, source);
        // Validated against the registry, so it can only follow it.
        let media = media::config_from_env(&providers)?;
        let routing = routing::config_from_env(&providers)?;
        let stt = stt::config_from_env()?;
        let transformer = transformer::config_from_env()?;
        transformer.check(&media, &stt)?;
        capture::resolved(
            &registry::TRANSFORMER,
            transformer.configured(&media),
            Origin::Derived,
        );
        capture::resolved(
            &registry::STT_ENABLED,
            stt.endpoint.is_some(),
            Origin::Derived,
        );
        let provider_connect_timeout = positive_duration(
            &crate::effective_config::registry::CMAEG_PROVIDER_CONNECT_TIMEOUT_MS,
            2_000,
        )?;
        let provider_request_timeout = positive_duration(
            &crate::effective_config::registry::CMAEG_PROVIDER_REQUEST_TIMEOUT_MS,
            30_000,
        )?;
        let input = capture::unicode(&registry::CMAEG_PROVIDER_MAX_INFLIGHT);
        let source = capture::origin(&input);
        let provider_max_inflight = input
            .unwrap_or_else(|_| "256".to_owned())
            .parse::<usize>()
            .ok()
            .filter(|value| *value > 0)
            .ok_or_else(|| ConfigError::InvalidMaxInflight {
                value: capture::unicode(&registry::CMAEG_PROVIDER_MAX_INFLIGHT)
                    .unwrap_or_else(|_| "256".to_owned()),
            })?;
        capture::resolved(
            &registry::CMAEG_PROVIDER_MAX_INFLIGHT,
            provider_max_inflight as u64,
            source,
        );
        let management = ManagementConfig::from_env()?;
        let turns = TurnConfig::from_env()?;
        media.check_turn_timeout(turns.turn_timeout)?;
        Ok(Self {
            listen,
            metrics_listen,
            providers,
            provider_connect_timeout,
            provider_request_timeout,
            provider_max_inflight,
            management,
            cma_service_account: ServiceAccountConfig::from_env()?,
            channel_cache: ChannelCacheConfig::from_env()?,
            github_enabled: github_writes_enabled()?,
            native_bot_mentions_writes_enabled: routing::write_flag(
                "CMAEG_NATIVE_BOT_MENTIONS_WRITES_ENABLED",
            )?,
            thread_contract_writes_enabled: routing::write_flag(
                "CMAEG_THREAD_CONTRACT_WRITES_ENABLED",
            )?,
            profile_revisions_enabled: routing::write_flag(
                "CMAEG_CHANNEL_PROFILE_REVISIONS_ENABLED",
            )?,
            multi_consumer_writes_enabled: routing::write_flag(
                "CMAEG_MULTI_CONSUMER_WRITES_ENABLED",
            )?,
            dynamic_sources_writes_enabled: routing::write_flag(
                "CMAEG_DYNAMIC_SOURCES_WRITES_ENABLED",
            )?,
            native_discord_reactions_enabled: routing::write_flag(
                "CMAEG_DISCORD_REACTIONS_ENABLED",
            )?,
            native_lark_conversation_history_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_CONVERSATION_HISTORY_ENABLED",
            )?,
            native_lark_mixed_history_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_MIXED_HISTORY_ENABLED",
            )?,
            native_discord_conversation_history_enabled: routing::write_flag(
                "CMAEG_NATIVE_DISCORD_CONVERSATION_HISTORY_ENABLED",
            )?,
            native_telegram_topic_lifecycle_enabled: routing::write_flag(
                "CMAEG_NATIVE_TELEGRAM_TOPIC_LIFECYCLE_ENABLED",
            )?,
            native_telegram_topic_creation_enabled: routing::write_flag(
                "CMAEG_NATIVE_TELEGRAM_TOPIC_CREATION_ENABLED",
            )?,
            native_telegram_general_topic_lifecycle_enabled: routing::write_flag(
                "CMAEG_NATIVE_TELEGRAM_GENERAL_TOPIC_LIFECYCLE_ENABLED",
            )?,
            native_discord_thread_lifecycle_enabled: routing::write_flag(
                "CMAEG_NATIVE_DISCORD_THREAD_LIFECYCLE_ENABLED",
            )?,
            native_discord_thread_history_enabled: routing::write_flag(
                "CMAEG_NATIVE_DISCORD_THREAD_HISTORY_ENABLED",
            )?,
            native_telegram_message_events_writes_enabled: routing::write_flag(
                "CMAEG_NATIVE_TELEGRAM_MESSAGE_EVENTS_WRITES_ENABLED",
            )?,
            native_telegram_member_joins_enabled: routing::write_flag(
                "CMAEG_NATIVE_TELEGRAM_MEMBER_JOINS_ENABLED",
            )?,
            relay_telegram_member_joins_enabled: routing::write_flag(
                "CMAEG_RELAY_TELEGRAM_MEMBER_JOINS_ENABLED",
            )?,
            managed_telegram_setup_enabled: routing::write_flag(
                "CMAEG_MANAGED_TELEGRAM_SETUP_ENABLED",
            )?,
            native_lark_writes_enabled: routing::write_flag("CMAEG_NATIVE_LARK_WRITES_ENABLED")?,
            native_lark_intake_enabled: routing::write_flag("CMAEG_NATIVE_LARK_INTAKE_ENABLED")?,
            native_lark_media_enabled: routing::write_flag("CMAEG_NATIVE_LARK_MEDIA_ENABLED")?,
            native_lark_stickers_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_STICKERS_ENABLED",
            )?,
            native_whatsapp_groups_writes_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_GROUPS_WRITES_ENABLED",
            )?,
            native_whatsapp_groups_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_GROUPS_ENABLED",
            )?,
            native_telegram_media_control_edits_enabled: routing::write_flag(
                "CMAEG_NATIVE_TELEGRAM_MEDIA_CONTROL_EDITS_ENABLED",
            )?,
            native_telegram_media_controls_enabled: routing::write_flag(
                "CMAEG_NATIVE_TELEGRAM_MEDIA_CONTROLS_ENABLED",
            )?,
            native_split_text_refs_enabled: routing::write_flag(
                "CMAEG_NATIVE_SPLIT_TEXT_REFS_ENABLED",
            )?,
            native_telegram_media_edits_enabled: routing::write_flag(
                "CMAEG_NATIVE_TELEGRAM_MEDIA_EDITS_ENABLED",
            )?,
            native_discord_media_controls_enabled: routing::write_flag(
                "CMAEG_NATIVE_DISCORD_MEDIA_CONTROLS_ENABLED",
            )?,
            native_discord_media_card_edits_enabled: routing::write_flag(
                "CMAEG_NATIVE_DISCORD_MEDIA_CARD_EDITS_ENABLED",
            )?,
            native_discord_media_card_sets_enabled: routing::write_flag(
                "CMAEG_NATIVE_DISCORD_MEDIA_CARD_SETS_ENABLED",
            )?,
            native_discord_media_card_replacements_enabled: routing::write_flag(
                "CMAEG_NATIVE_DISCORD_MEDIA_CARD_REPLACEMENTS_ENABLED",
            )?,
            native_discord_media_edits_enabled: routing::write_flag(
                "CMAEG_NATIVE_DISCORD_MEDIA_EDITS_ENABLED",
            )?,
            native_lark_controls_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_CONTROLS_ENABLED",
            )?,
            native_lark_forms_enabled: routing::write_flag("CMAEG_NATIVE_LARK_FORMS_ENABLED")?,
            native_lark_message_effects_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_MESSAGE_EFFECTS_ENABLED",
            )?,
            native_lark_received_reactions_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_RECEIVED_REACTIONS_ENABLED",
            )?,
            native_whatsapp_message_events_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_MESSAGE_EVENTS_ENABLED",
            )?,
            native_whatsapp_forms_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_FORMS_ENABLED",
            )?,
            native_whatsapp_flow_writes_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_FLOW_WRITES_ENABLED",
            )?,
            native_typing_enabled: routing::write_flag("CMAEG_NATIVE_TYPING_ENABLED")?,
            native_whatsapp_writes_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_WRITES_ENABLED",
            )?,
            native_lark_thread_start_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_THREAD_START_ENABLED",
            )?,
            native_lark_media_controls_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_MEDIA_CONTROLS_ENABLED",
            )?,
            native_discord_voice_enabled: routing::write_flag(
                "CMAEG_NATIVE_DISCORD_VOICE_ENABLED",
            )?,
            native_media_presentations_enabled: routing::write_flag(
                "CMAEG_NATIVE_MEDIA_PRESENTATIONS_ENABLED",
            )?,
            native_telegram_structured_replies_enabled: routing::write_flag(
                "CMAEG_NATIVE_TELEGRAM_STRUCTURED_REPLIES_ENABLED",
            )?,
            native_whatsapp_structured_replies_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_STRUCTURED_REPLIES_ENABLED",
            )?,
            native_telegram_albums_enabled: routing::write_flag(
                "CMAEG_NATIVE_TELEGRAM_ALBUMS_ENABLED",
            )?,
            native_lark_multi_image_controls_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_MULTI_IMAGE_CONTROLS_ENABLED",
            )?,
            native_lark_media_card_replacements_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_MEDIA_CARD_REPLACEMENTS_ENABLED",
            )?,
            native_lark_outbound_media_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_OUTBOUND_MEDIA_ENABLED",
            )?,
            native_lark_sticker_replies_enabled: routing::write_flag(
                "CMAEG_NATIVE_LARK_STICKER_REPLIES_ENABLED",
            )?,
            native_whatsapp_outbound_media_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_OUTBOUND_MEDIA_ENABLED",
            )?,
            native_whatsapp_interactions_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_INTERACTIONS_ENABLED",
            )?,
            native_whatsapp_media_controls_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_MEDIA_CONTROLS_ENABLED",
            )?,
            native_whatsapp_reactions_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_REACTIONS_ENABLED",
            )?,
            native_telegram_received_reactions_enabled: routing::telegram_received_reactions()?,
            native_discord_received_reactions_enabled: routing::discord_received_reactions()?,
            native_whatsapp_templates_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_TEMPLATES_ENABLED",
            )?,
            native_whatsapp_media_enabled: routing::write_flag(
                "CMAEG_NATIVE_WHATSAPP_MEDIA_ENABLED",
            )?,
            native_discord_writes_enabled: routing::write_flag(
                "CMAEG_NATIVE_DISCORD_WRITES_ENABLED",
            )?,
            relay_raw_verification_writes_enabled: routing::write_flag(
                "CMAEG_RELAY_RAW_VERIFICATION_WRITES_ENABLED",
            )?,
            lark_message_effects_writes_enabled: routing::write_flag(
                "CMAEG_LARK_MESSAGE_EFFECTS_WRITES_ENABLED",
            )?,
            lark_resource_writes_enabled: routing::write_flag(
                "CMAEG_LARK_RESOURCE_WRITES_ENABLED",
            )?,
            outbound_messages_writes_enabled: routing::write_flag(
                "CMAEG_OUTBOUND_MESSAGES_WRITES_ENABLED",
            )?,
            event_side_messages_enabled: routing::write_flag("CMAEG_EVENT_SIDE_MESSAGES_ENABLED")?,
            ingress: IngressConfig::from_env()?,
            turns,
            delivery: DeliveryConfig::from_env()?,
            media,
            native_discord: native_discord::config_from_env(&routing)?,
            routing,
            stt,
            transformer,
            console: ConsoleConfig::from_env()?,
        })
    }
}
